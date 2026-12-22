// Bob's locked box (secret-box.js), read only: every password, passcode, token and key Bob saves is kept on disk as
// "bobsecret1:" + base64(iv, tag, AES-256-GCM of the words, with "bob secret box" as the associated data). The box key
// that opens them is made once per Bob and handed to the computer's own key keeper, named in inn/bob/secret-box.json:
//   dpapi     Windows (PowerShell's ProtectedData for this Windows account; the wrapped key sits in the JSON file)
//   keychain  the Mac's login Keychain ("Bob secret box", the account named by the box's id)
//   libsecret the Linux Secret Service through secret-tool
//   file      ~/.config/bob/secret-box-<id>.key, a key file only this account can read
// The box's id is the first 16 hex digits of SHA-256 of the data folder's full path.
//
// With no Node behind bob-core, a home with no secret-box.json gets its box here (`make_if_none`), the way Node makes
// one at its first start, so its keys and passcodes can be saved locked. A box that is there is only ever opened: a
// second key would lock out everything saved with the first. With Node behind, the box is Node's to make.
// Under a test (BOB_TEST=1) Node keeps its box key in memory only, so nothing sealed on disk opens: Rust does the same.
// The key keepers are asked through `Outside`, so tests pass a fake; nothing here prints or logs a key or a secret.
//
// The passcode lock's key (lock.js, vault.js) is here too: the data key that "Lock my chats and memory" scrambles
// chats and memory with is kept in config.json wrapped by scrypt(passcode). `unwrap_key` opens it from a typed
// passcode and `unseal` opens a scrambled file with it (safety_routes.rs, people.rs).

use crate::crypto::{base64_decode, gcm_open, gcm_seal, hex_decode, scrypt};
use crate::outside::Outside;
use crate::{js, Machine};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const PREFIX: &str = "bobsecret1:";
const AAD: &[u8] = b"bob secret box";
const SERVICE: &str = "Bob secret box";
/// execFileSync's timeout for the key keepers.
const KEEPER_TIMEOUT: Duration = Duration::from_secs(20);

/// secret-box.js isLocked.
pub fn is_locked(v: &str) -> bool {
    v.starts_with(PREFIX)
}

/// secret-box.js boxId: the box's name with the key keepers.
pub fn box_id(data_dir: &Path) -> String {
    crate::hash::sha256_hex(js::ps(&js::resolve(data_dir)).as_bytes())[..16].to_string()
}

/// The box as Node holds it after start: its key when it opened, how it is kept, and whether it is stuck.
pub struct LockedBox {
    key: Option<[u8; 32]>,
    pub how: String,
    pub stuck: bool,
}

impl Drop for LockedBox {
    fn drop(&mut self) {
        if let Some(k) = self.key.as_mut() {
            k.iter_mut().for_each(|b| *b = 0);
        }
    }
}

impl std::fmt::Debug for LockedBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the key.
        f.debug_struct("LockedBox").field("ready", &self.key.is_some()).field("how", &self.how).field("stuck", &self.stuck).finish()
    }
}

impl LockedBox {
    /// A box with no key: every sealed value reads as empty.
    pub fn closed(how: &str, stuck: bool) -> Self {
        LockedBox { key: None, how: how.into(), stuck }
    }
    /// A box with this key (tests, and the cut-over).
    pub fn with_key(key: [u8; 32], how: &str) -> Self {
        LockedBox { key: Some(key), how: how.into(), stuck: false }
    }
    pub fn ready(&self) -> bool {
        self.key.is_some()
    }

    /// Box.open: the plain words of a sealed value; a value that isn't sealed as it is; "" when the box can't open it.
    pub fn open(&self, v: &str) -> String {
        let Some(rest) = v.strip_prefix(PREFIX) else { return v.to_string() };
        let Some(key) = &self.key else { return String::new() };
        let buf = base64_decode(rest);
        if buf.len() < 12 {
            return String::new();
        }
        let iv: [u8; 12] = buf[..12].try_into().unwrap();
        let tag = &buf[12..buf.len().min(28)];
        let body = if buf.len() > 28 { &buf[28..] } else { &[][..] };
        match gcm_open(key, &iv, AAD, body, tag) {
            Some(p) => String::from_utf8_lossy(&p).into_owned(),
            None => String::new(),
        }
    }

    /// Box.seal with a given IV (Node draws it at random): for tests and fixtures.
    pub fn seal_with_iv(&self, text: &str, iv: [u8; 12]) -> Option<String> {
        if text.is_empty() || is_locked(text) {
            return Some(text.to_string());
        }
        let key = self.key.as_ref()?;
        let (ct, tag) = gcm_seal(key, &iv, AAD, text.as_bytes());
        let mut all = iv.to_vec();
        all.extend_from_slice(&tag);
        all.extend_from_slice(&ct);
        Some(format!("{PREFIX}{}", crate::storybook::base64(&all)))
    }
}

/// secret-box.js checkKey: exactly 32 bytes.
fn check_key(b: Vec<u8>) -> Option<[u8; 32]> {
    b.try_into().ok()
}

/// One key keeper's unwrap: the box key, or None when the keeper isn't there or gives nothing back.
fn unwrap_with(how: &str, kept: &Value, id: &str, m: &Machine, out: &dyn Outside) -> Option<[u8; 32]> {
    match how {
        "dpapi" => {
            let head = "Add-Type -AssemblyName System.Security; $e=[Text.Encoding]::UTF8.GetBytes('bob secret box'); $b=[Convert]::FromBase64String([Console]::In.ReadLine());";
            let script = format!("{head} [Convert]::ToBase64String([Security.Cryptography.ProtectedData]::Unprotect($b,$e,'CurrentUser'))");
            let args: Vec<String> = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script].iter().map(|s| s.to_string()).collect();
            let input = format!("{}\n", js::string(Some(kept)));
            let got = out.run_input("powershell.exe", &args, input.as_bytes(), KEEPER_TIMEOUT)?;
            check_key(base64_decode(got.trim()))
        }
        "keychain" => {
            let args: Vec<String> = ["find-generic-password", "-s", SERVICE, "-a", id, "-w"].iter().map(|s| s.to_string()).collect();
            check_key(hex_decode(out.run("/usr/bin/security", &args, KEEPER_TIMEOUT)?.trim()))
        }
        "libsecret" => {
            let args: Vec<String> = ["lookup", "service", "bob-secret-box", "account", id].iter().map(|s| s.to_string()).collect();
            check_key(hex_decode(out.run("secret-tool", &args, KEEPER_TIMEOUT)?.trim()))
        }
        "file" => {
            let f = m.home_dir.join(".config").join("bob").join(format!("secret-box-{id}.key"));
            let t = std::fs::read(f).ok()?;
            let t = String::from_utf8_lossy(&t).replace("\r\n", "").replace('\n', "");
            check_key(hex_decode(js::trim(&t)))
        }
        _ => None,
    }
}

/// secret-box.js keepersFor: the keepers this computer has, by how they're named in secret-box.json.
fn keepers_for(m: &Machine) -> &'static [&'static str] {
    if m.env("BOB_TEST") == Some("1") {
        return &["test"];
    }
    match m.platform.as_str() {
        "win32" => &["dpapi", "file"],
        "darwin" => &["keychain", "file"],
        "android" => &["file"],
        _ => &["libsecret", "file"],
    }
}

/// secret-box.js openBox for a home whose box exists: the key from the keeper that
/// secret-box.json names, or a stuck box when that keeper isn't here or hands nothing back.
pub fn open_box(data_dir: &Path, m: &Machine, out: &dyn Outside) -> LockedBox {
    let saved = std::fs::read(data_dir.join("secret-box.json")).ok().and_then(|b| {
        let t = String::from_utf8_lossy(&b).into_owned();
        serde_json::from_str::<Value>(t.strip_prefix('\u{feff}').unwrap_or(&t)).ok()
    });
    let Some(saved) = saved.filter(|s| js::truthy(s.get("how"))) else { return LockedBox::closed("", false) };
    let how = js::string(saved.get("how"));
    if !keepers_for(m).contains(&how.as_str()) || how == "test" {
        // A test Bob keeps its key in memory only; a keeper from another system isn't here.
        return LockedBox::closed(&how, true);
    }
    match unwrap_with(&how, saved.get("kept").unwrap_or(&Value::Null), &box_id(data_dir), m, out) {
        Some(key) => LockedBox { key: Some(key), how, stuck: false },
        None => LockedBox::closed(&how, true),
    }
}

/// Hands the box key to one keeper and gives what secret-box.json keeps for it. None when the keeper isn't here. The key
/// must come back the same, so nothing is ever locked with a key that can't be had again.
fn wrap_with(how: &str, key: &[u8; 32], id: &str, m: &Machine, out: &dyn Outside) -> Option<Value> {
    let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
    let kept = match how {
        "dpapi" => {
            let head = "Add-Type -AssemblyName System.Security; $e=[Text.Encoding]::UTF8.GetBytes('bob secret box'); $b=[Convert]::FromBase64String([Console]::In.ReadLine());";
            let script = format!("{head} [Convert]::ToBase64String([Security.Cryptography.ProtectedData]::Protect($b,$e,'CurrentUser'))");
            let args: Vec<String> = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script].iter().map(|s| s.to_string()).collect();
            let got = out.run_input("powershell.exe", &args, format!("{}\n", crate::refs::base64(key)).as_bytes(), KEEPER_TIMEOUT)?;
            got.trim().to_string()
        }
        // `security -i` reads the command from its input, so the key never shows in the list of running programs.
        "keychain" => {
            out.run_input("/usr/bin/security", &["-i".into()], format!("add-generic-password -U -s \"{SERVICE}\" -a \"{id}\" -l \"{SERVICE}\" -w \"{hex}\"\n").as_bytes(), KEEPER_TIMEOUT)?;
            how.to_string()
        }
        "libsecret" => {
            let args: Vec<String> = ["store", &format!("--label={SERVICE}"), "service", "bob-secret-box", "account", id].iter().map(|s| s.to_string()).collect();
            out.run_input("secret-tool", &args, hex.as_bytes(), KEEPER_TIMEOUT)?;
            how.to_string()
        }
        "file" => {
            let f = m.home_dir.join(".config").join("bob").join(format!("secret-box-{id}.key"));
            std::fs::create_dir_all(f.parent()?).ok()?;
            private_file(&f, &format!("{hex}\n")).ok()?;
            how.to_string()
        }
        _ => return None,
    };
    let kept = Value::String(kept);
    (unwrap_with(how, &kept, id, m, out).as_ref() == Some(key)).then_some(kept)
}

/// Writes a file only this account can read, from its first byte.
fn private_file(f: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.create(true).write(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut h = o.open(f)?;
    #[cfg(unix)]
    h.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    h.write_all(text.as_bytes())?;
    h.sync_all()
}

/// secret-box.js openBox, the first time: a new key, handed to the best key keeper this computer has, and named in
/// secret-box.json. Nothing happens when that file is there in any shape. Whether a box was made.
pub fn make_if_none(data_dir: &Path, m: &Machine, out: &dyn Outside, now: f64) -> bool {
    let file = data_dir.join("secret-box.json");
    if file.exists() || std::fs::create_dir_all(data_dir).is_err() {
        return false;
    }
    let Ok(key) = <[u8; 32]>::try_from(crate::vault::random_bytes(32)) else { return false };
    let id = box_id(data_dir);
    keepers_for(m).iter().any(|how| {
        let Some(kept) = wrap_with(how, &key, &id, m, out) else { return false };
        let v = serde_json::json!({ "v": 1, "how": how, "kept": kept, "made": js::iso_time(now) });
        let part = data_dir.join("secret-box.json.part");
        private_file(&part, &crate::saving::spaced(&v, 1)).and_then(|_| std::fs::rename(&part, &file)).is_ok()
    })
}

/// The box as `Brain` keeps it: opened once, and again only when secret-box.json changes (Node opens it at start and
/// again when Settings starts a new box).
#[derive(Default)]
pub struct BoxCache(std::sync::Mutex<Option<(Vec<u8>, std::sync::Arc<LockedBox>)>>);

impl BoxCache {
    pub fn get(&self, data_dir: &Path, m: &Machine, out: &dyn Outside) -> std::sync::Arc<LockedBox> {
        let now = std::fs::read(data_dir.join("secret-box.json")).unwrap_or_default();
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((seen, b)) = g.as_ref() {
            if *seen == now {
                return b.clone();
            }
        }
        let b = std::sync::Arc::new(open_box(data_dir, m, out));
        *g = Some((now, b.clone()));
        b
    }

    /// An open box for a test, without this computer's key keeper.
    #[cfg(test)]
    pub fn put(&self, data_dir: &Path, b: LockedBox) {
        let now = std::fs::read(data_dir.join("secret-box.json")).unwrap_or_default();
        *self.0.lock().unwrap() = Some((now, std::sync::Arc::new(b)));
    }
}

// ---------------------------------------------------------------- keys saved in Settings (keys.json)

/// The name a key is saved under: capital letters, digits and _, 3 to 64 long, starting with a letter.
pub fn key_name_ok(k: &str) -> bool {
    (3..=64).contains(&k.len()) && k.starts_with(|c: char| c.is_ascii_uppercase()) && k.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
}

/// secret-box.js loadKeys: keys.json as an object (a byte-order mark dropped), or empty. While a person other than the
/// owner is in (people.rs), it is their own keys.json.
pub fn load_keys(data_dir: &Path) -> Map<String, Value> {
    match crate::people::current(data_dir) {
        Some(w) => crate::people::person_keys(&w),
        None => owner_keys(data_dir),
    }
}

/// The owner's keys, whoever is in.
fn owner_keys(data_dir: &Path) -> Map<String, Value> {
    let t = std::fs::read(data_dir.join("keys.json")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    match serde_json::from_str::<Value>(t.strip_prefix('\u{feff}').unwrap_or(&t)) {
        Ok(Value::Object(o)) => o,
        _ => Map::new(),
    }
}

/// secret-box.js forUser: the person whose key store holds this name now, or None for the owner's.
fn holder(data_dir: &Path, name: &str) -> Option<crate::people::Who> {
    crate::people::current(data_dir).filter(|_| !crate::people::OWNER_KEYS.contains(&name))
}

/// secret-box.js keyNames: the names saved, sorted.
pub fn key_names(data_dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = load_keys(data_dir).keys().filter(|k| key_name_ok(k)).cloned().collect();
    v.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    v
}

/// secret-box.js savedKey: a key saved in Settings, opened ("" when it isn't there or the box can't open it). While a
/// person is in, only their own; BOB_EMAIL_PASSWORD is then the app password of their own account.
pub fn saved_key(data_dir: &Path, b: &LockedBox, name: &str) -> String {
    let keys = match holder(data_dir, name) {
        Some(w) if name == "BOB_EMAIL_PASSWORD" => return crate::people::email_password_of(&w, b),
        Some(w) => crate::people::person_keys(&w),
        None => owner_keys(data_dir),
    };
    match keys.get(name) {
        Some(Value::String(v)) => b.open(v),
        _ => String::new(),
    }
}

/// Whether a key is saved under this name, without opening it (a locked one counts).
pub fn has_key(data_dir: &Path, name: &str) -> bool {
    let keys = match holder(data_dir, name) {
        Some(w) => crate::people::person_keys(&w),
        None => owner_keys(data_dir),
    };
    keys.get(name).and_then(Value::as_str).is_some_and(|s| !js::trim(s).is_empty())
}

/// secret-box.js keyValue's first half: the key in the computer's environment, which is the owner's. While a person is
/// in it counts for nothing, except for the names that stay the owner's.
pub fn env_key(data_dir: &Path, m: &Machine, name: &str) -> Option<String> {
    if holder(data_dir, name).is_some() {
        return None;
    }
    m.env(name).filter(|v| !v.is_empty()).map(str::to_string)
}

/// The words Node gives a keeper (secret-box.js KEEPERS' labels), for "can't open his locked secrets (...)".
pub fn keeper_label(how: &str) -> String {
    match how {
        "dpapi" => "Windows (DPAPI, this Windows account only)".into(),
        "keychain" => "the Mac Keychain".into(),
        "libsecret" => "the Linux key keeper (Secret Service)".into(),
        "file" => "a key file only your account can read".into(),
        "" | "none" => "no key keeper".into(),
        h => h.into(),
    }
}

/// secret-box.js keepers' labels (the same words as `keeper_label`).
pub fn box_label(how: &str) -> String {
    keeper_label(how)
}

/// secret-box.js saveKey for the owner, with the switch read from settings (lockSecrets, on by default) and the refusal
/// in words: the one writer for a key kept locked (a password, a private calendar link, a service key). Read it back
/// with `saved_key`. `Brain::save_key` calls this with the brain's own box.
pub fn save_key_cfg(cfg: &Value, data_dir: &Path, bx: &LockedBox, name: &str, value: &str) -> Result<(), String> {
    save_key(data_dir, cfg.get("lockSecrets") != Some(&Value::Bool(false)), bx, name, value).map_err(|e| e.words())
}

/// Why a key wasn't saved (secret-box.js saveKey throwing).
#[derive(Debug, PartialEq)]
pub enum KeyNotSaved {
    /// The name isn't capital letters, digits and _.
    BadName,
    /// Locked secrets are on and the box is there but can't be opened (BoxStuck): Node's words.
    Stuck(String),
    /// Locked secrets are on and this home has no box: no key keeper took one (`make_if_none`).
    NoBox,
    /// The file couldn't be written.
    Io(String),
}

impl KeyNotSaved {
    pub fn words(&self) -> String {
        match self {
            KeyNotSaved::BadName => "A key name is capital letters, digits and _, like HF_TOKEN.".into(),
            KeyNotSaved::Stuck(m) | KeyNotSaved::Io(m) => m.clone(),
            KeyNotSaved::NoBox => "Couldn't save the key: this computer has no locked box for keys yet.".into(),
        }
    }
}

impl LockedBox {
    /// Box.seal with a fresh random IV, as Node draws one.
    pub fn seal(&self, text: &str) -> Option<String> {
        let iv: [u8; 12] = crate::agent::live::random_bytes(12).try_into().ok()?;
        self.seal_with_iv(text, iv)
    }
}

/// Every text in `v` sealed (sealCopy with all: true); false when one couldn't be.
fn seal_all(v: &mut Value, b: &LockedBox, depth: usize) -> bool {
    if depth > 10 {
        return true;
    }
    match v {
        Value::String(s) if !s.is_empty() => match b.seal(s) {
            Some(sealed) => {
                *s = sealed;
                true
            }
            None => false,
        },
        Value::Object(o) => o.values_mut().all(|x| seal_all(x, b, depth + 1)),
        Value::Array(a) => a.iter_mut().all(|x| seal_all(x, b, depth + 1)),
        _ => true,
    }
}

/// Whether `v` holds a text that isn't sealed (plainCount with all: true).
fn any_plain(v: &Value, depth: usize) -> bool {
    if depth > 10 {
        return false;
    }
    match v {
        Value::String(s) => !s.is_empty() && !is_locked(s),
        Value::Object(o) => o.values().any(|x| any_plain(x, depth + 1)),
        Value::Array(a) => a.iter().any(|x| any_plain(x, depth + 1)),
        _ => false,
    }
}

/// secret-box.js saveKey (the owner's keys, inn/bob/keys.json): the value trimmed and saved under `name`, or the name
/// taken away when the value is empty. With locked secrets on (`lock_on`, the default) every key in the file is
/// written sealed with the box; a box that can't be opened refuses as Node's does (BoxStuck) while a key would be left
/// plain. Written whole with one space, as writeSecretJson(cfg, keysFile, all, 1, { all: true }).
pub fn save_key(data_dir: &Path, lock_on: bool, b: &LockedBox, name: &str, value: &str) -> Result<(), KeyNotSaved> {
    if !key_name_ok(name) {
        return Err(KeyNotSaved::BadName);
    }
    if let Some(w) = crate::people::current(data_dir) {
        if crate::people::OWNER_KEYS.contains(&name) {
            return Err(KeyNotSaved::Io("Only the owner can change that one.".into()));
        }
        return crate::people::save_person_key(&w, b, name, value).map_err(KeyNotSaved::Io);
    }
    let mut all = owner_keys(data_dir);
    let v = crate::js::trim(value);
    if v.is_empty() {
        all.shift_remove(name);
    } else {
        all.insert(name.into(), Value::String(v.to_string()));
    }
    let mut out = Value::Object(all);
    if lock_on {
        if b.ready() {
            if !seal_all(&mut out, b, 0) {
                return Err(KeyNotSaved::Io("Couldn't save the key.".into()));
            }
        } else if any_plain(&out, 0) {
            if b.how.is_empty() && !b.stuck {
                return Err(KeyNotSaved::NoBox);
            }
            return Err(KeyNotSaved::Stuck(format!("Locked secrets can't be opened ({}). Start a new box in Settings, This computer, Locked secrets.", keeper_label(&b.how))));
        }
    }
    crate::saving::save_json(&data_dir.join("keys.json"), &out, 1).map_err(|e| KeyNotSaved::Io(e.to_string()))
}

/// secret-box.js openCopy: a copy with every secret opened (`all`: every string, as for an app's environment).
pub fn open_copy(v: &Value, b: &LockedBox, all: bool) -> Value {
    fn walk(v: &mut Value, b: &LockedBox, all: bool, depth: usize) {
        if depth > 10 {
            return;
        }
        let Value::Object(o) = v else {
            if let Value::Array(a) = v {
                for (i, x) in a.iter_mut().enumerate() {
                    open_one(&i.to_string(), x, b, all, depth);
                }
            }
            return;
        };
        for (k, x) in o.iter_mut() {
            open_one(k, x, b, all, depth);
        }
    }
    fn open_one(k: &str, x: &mut Value, b: &LockedBox, all: bool, depth: usize) {
        match x {
            Value::String(s) if !s.is_empty() && (all || crate::config::SECRET_FIELDS.contains(&k)) => *s = b.open(s),
            Value::Object(_) | Value::Array(_) => walk(x, b, all, depth + 1),
            _ => {}
        }
    }
    let mut c = v.clone();
    walk(&mut c, b, all, 0);
    c
}

// ---------------------------------------------------------------- the passcode lock's key (lock.js, vault.js)

/// vault.js MAGIC: a scrambled chat or memory file starts with it.
pub const VAULT_MAGIC: &[u8] = b"BOBVAULT1\n";

/// lock.js unwrapKey: the data key when the passcode is right, else None. Err when the passcode holds characters
/// Node would change with NFC first (Rust carries no composition tables).
pub fn unwrap_key(code: &str, salt: &str, wrapped: &str) -> Result<Option<[u8; 32]>, String> {
    if salt.is_empty() || wrapped.is_empty() {
        return Ok(None);
    }
    if crate::chat_export::needs_nfc(code) {
        return Err("not ported yet: a passcode with combining marks (Unicode composition)".into());
    }
    let kek: [u8; 32] = scrypt(code.as_bytes(), &base64_decode(salt), 1 << 14, 8, 1, 32).try_into().unwrap();
    let b = base64_decode(wrapped);
    if b.len() < 12 {
        return Ok(None);
    }
    let iv: [u8; 12] = b[..12].try_into().unwrap();
    let tag = &b[12..b.len().min(28)];
    let body = if b.len() > 28 { &b[28..] } else { &[][..] };
    Ok(gcm_open(&kek, &iv, &[], body, tag).and_then(check_key))
}

/// vault.js unseal: a file's words, plain or scrambled. None when it is scrambled and the key doesn't open it (Node
/// throws there).
pub fn unseal(buf: &[u8], key: &[u8; 32]) -> Option<String> {
    let Some(rest) = buf.strip_prefix(VAULT_MAGIC) else { return Some(String::from_utf8_lossy(buf).into_owned()) };
    if rest.len() < 28 {
        return None;
    }
    let iv: [u8; 12] = rest[..12].try_into().unwrap();
    gcm_open(key, &iv, &[], &rest[28..], &rest[12..28]).map(|p| String::from_utf8_lossy(&p).into_owned())
}

/// Where the file keeper keeps a box key, for tests that make one.
pub fn file_keeper_path(m: &Machine, data_dir: &Path) -> PathBuf {
    m.home_dir.join(".config").join("bob").join(format!("secret-box-{}.key", box_id(data_dir)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Made-up keys only.
    const KEY: [u8; 32] = [7u8; 32];

    /// A program the keeper ran: its file, arguments and what it was handed on stdin.
    type Asked = (String, Vec<String>, Vec<u8>);

    struct Keeper {
        answer: Option<String>,
        asked: std::sync::Mutex<Vec<Asked>>,
    }
    impl Outside for Keeper {
        fn run(&self, file: &str, args: &[String], _t: Duration) -> Option<String> {
            self.asked.lock().unwrap().push((file.into(), args.to_vec(), vec![]));
            self.answer.clone()
        }
        fn run_input(&self, file: &str, args: &[String], input: &[u8], _t: Duration) -> Option<String> {
            self.asked.lock().unwrap().push((file.into(), args.to_vec(), input.to_vec()));
            self.answer.clone()
        }
        fn get(&self, _u: &str, _h: &[(String, String)]) -> Result<crate::outside::WebReply, String> {
            Err("no web in tests".into())
        }
    }

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ls-box-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_home_with_no_box_gets_one_and_a_box_there_is_left_alone() {
        struct Nobody;
        impl Outside for Nobody {
            fn run(&self, _: &str, _: &[String], _: Duration) -> Option<String> {
                None
            }
            fn get(&self, _: &str, _: &[(String, String)]) -> Result<crate::outside::WebReply, String> {
                Err("offline".into())
            }
        }
        let dir = std::env::temp_dir().join(format!("ls-new-box-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut m = Machine::test();
        assert!(!make_if_none(&dir.join("inn/bob"), &m, &Nobody, 0.0), "under a test the computer's keepers are left alone");
        m.env.remove("BOB_TEST");
        m.home_dir = dir.join("user");
        let data = dir.join("inn/bob");
        // No key keeper answers here, so the key goes in a file only this account can read.
        assert!(make_if_none(&data, &m, &Nobody, 1_772_445_600_000.0));
        let said = std::fs::read_to_string(data.join("secret-box.json")).unwrap();
        assert!(said.contains("\"how\": \"file\"") && !said.contains(std::fs::read_to_string(m.home_dir.join(format!(".config/bob/secret-box-{}.key", box_id(&data)))).unwrap().trim()), "{said}");
        let b = open_box(&data, &m, &Nobody);
        assert!(b.ready());
        assert_eq!(b.open(&b.seal("a passcode").unwrap()), "a passcode");
        assert!(!make_if_none(&data, &m, &Nobody, 0.0), "never a second key");
        assert_eq!(std::fs::read_to_string(data.join("secret-box.json")).unwrap(), said);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let f = m.home_dir.join(format!(".config/bob/secret-box-{}.key", box_id(&data)));
            assert_eq!(std::fs::metadata(f).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_value_sealed_by_node_opens_with_its_key_only() {
        // Sealed with Node 22's AES-256-GCM as secret-box.js Box.seal does (opened by Box.open), made-up key [7; 32].
        let sealed = "bobsecret1:AAECAwQFBgcICQoL/LqDArcm03o0gDjxjzJ4KXXgjRUwfKlpA92O+Yw=";
        let b = LockedBox::with_key(KEY, "file");
        assert_eq!(b.open(sealed), "made-up token");
        assert_eq!(b.seal_with_iv("made-up token", std::array::from_fn(|i| i as u8)).unwrap(), sealed);
        assert_eq!(b.open("plain words"), "plain words");
        assert_eq!(LockedBox::with_key([8u8; 32], "file").open(sealed), "", "another box's key opens nothing");
        assert_eq!(LockedBox::closed("file", true).open(sealed), "");
        assert_eq!(b.open("bobsecret1:AAEC"), "", "a cut-off value is empty");
        assert!(!format!("{b:?}").contains('7'), "the key never shows");
    }

    #[test]
    fn the_box_opens_with_the_keeper_secret_box_json_names() {
        let dir = temp("open");
        let mut m = Machine::test();
        m.platform = "linux".into();
        m.home_dir = dir.join("home");
        // A Bob that isn't a test one (Machine::test sets BOB_TEST, which keeps the key in memory only; tried below).
        m.env.remove("BOB_TEST");
        let none = Keeper { answer: None, asked: Default::default() };
        assert!(!open_box(&dir, &m, &none).stuck, "no box yet: nothing sealed opens, and nothing is stuck");
        std::fs::write(dir.join("secret-box.json"), r#"{"v":1,"how":"file","kept":"file"}"#).unwrap();
        assert!(open_box(&dir, &m, &none).stuck, "no key file");
        let f = file_keeper_path(&m, &dir);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, format!("{}\r\n", "07".repeat(32))).unwrap();
        assert!(open_box(&dir, &m, &none).ready());
        std::fs::write(&f, "07".repeat(31)).unwrap();
        assert!(open_box(&dir, &m, &none).stuck, "a key that isn't 32 bytes");
        // The Secret Service, asked by the box's id.
        std::fs::write(dir.join("secret-box.json"), "\u{feff}{\"how\":\"libsecret\",\"kept\":\"libsecret\"}").unwrap();
        let k = Keeper { answer: Some(format!("{}\n", "07".repeat(32))), asked: Default::default() };
        assert!(open_box(&dir, &m, &k).ready());
        assert_eq!(k.asked.lock().unwrap()[0].1, ["lookup", "service", "bob-secret-box", "account", &box_id(&dir)]);
        // A Mac's keeper on Linux, and a test Bob, open nothing.
        std::fs::write(dir.join("secret-box.json"), r#"{"how":"keychain","kept":"keychain"}"#).unwrap();
        assert!(open_box(&dir, &m, &k).stuck);
        m.platform = "darwin".into();
        assert!(open_box(&dir, &m, &k).ready());
        assert_eq!(k.asked.lock().unwrap()[1].0, "/usr/bin/security");
        m.env.insert("BOB_TEST".into(), "1".into());
        assert!(open_box(&dir, &m, &k).stuck);
        // Windows' DPAPI gets the wrapped key on its input.
        m.env.remove("BOB_TEST");
        m.platform = "win32".into();
        std::fs::write(dir.join("secret-box.json"), r#"{"how":"dpapi","kept":"AAAA"}"#).unwrap();
        let d = Keeper { answer: Some("BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=\r\n".into()), asked: Default::default() };
        assert!(open_box(&dir, &m, &d).ready());
        let asked = d.asked.lock().unwrap();
        assert_eq!(asked[0].0, "powershell.exe");
        assert_eq!(asked[0].2, b"AAAA\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keys_and_app_settings_open_through_the_box() {
        let dir = temp("keys");
        let b = LockedBox::with_key(KEY, "file");
        let sealed = b.seal_with_iv("made-up value", [1; 12]).unwrap();
        std::fs::write(dir.join("keys.json"), json!({ "HF_TOKEN": sealed, "plain_name": "x", "BOB_X": "plain" }).to_string()).unwrap();
        assert_eq!(key_names(&dir), ["BOB_X", "HF_TOKEN"]);
        assert_eq!(saved_key(&dir, &b, "HF_TOKEN"), "made-up value");
        assert_eq!(saved_key(&dir, &LockedBox::closed("", false), "HF_TOKEN"), "");
        assert_eq!(saved_key(&dir, &b, "BOB_X"), "plain");
        let env = json!({ "A": sealed, "B": "", "C": { "key": sealed, "other": sealed } });
        assert_eq!(open_copy(&env, &b, true), json!({ "A": "made-up value", "B": "", "C": { "key": "made-up value", "other": "made-up value" } }));
        assert_eq!(open_copy(&env, &b, false), json!({ "A": sealed, "B": "", "C": { "key": "made-up value", "other": sealed } }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_passcode_opens_the_data_key_and_the_key_opens_a_chat() {
        // From Node 22's lock.js wrapKey and vault.js seal, with a made-up passcode, salt, IVs and data key [5; 32].
        let salt = "CQkJCQkJCQkJCQkJCQkJCQ==";
        let wrapped = "AgICAgICAgICAgICfNjF8sJmPVQuX2+R3YMhpWs6Goz8b7qJHF1dEdblunjEZbmOhBHf058uDn5I5adN";
        assert_eq!(unwrap_key("test passcode", salt, wrapped).unwrap(), Some([5u8; 32]));
        assert_eq!(unwrap_key("wrong", salt, wrapped).unwrap(), None);
        assert_eq!(unwrap_key("test passcode", "", wrapped).unwrap(), None);
        assert!(unwrap_key("cafe\u{301}", salt, wrapped).is_err(), "NFC is Node's, not ported");
        let mut chat = VAULT_MAGIC.to_vec();
        chat.extend(crate::crypto::base64_decode("AwMDAwMDAwMDAwMDVHwRa3fRsj0z3m3OKzc9a12s"));
        assert_eq!(unseal(&chat, &[5u8; 32]).as_deref(), Some("[]"));
        assert_eq!(unseal(&chat, &[6u8; 32]), None);
        assert_eq!(unseal(b"[1]", &[6u8; 32]).as_deref(), Some("[1]"));
    }

    #[test]
    fn a_saved_key_is_sealed_and_an_empty_one_taken_away() {
        let dir = std::env::temp_dir().join(format!("ls-save-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let b = LockedBox::with_key([7; 32], "file");
        std::fs::write(dir.join("keys.json"), json!({ "HF_TOKEN": "plain one" }).to_string()).unwrap();
        save_key(&dir, true, &b, "XAI_API_KEY", "  xai-made-up  ").unwrap();
        let k = load_keys(&dir);
        assert!(k.values().all(|v| is_locked(v.as_str().unwrap())), "every key sealed, the old plain one too");
        assert_eq!(saved_key(&dir, &b, "XAI_API_KEY"), "xai-made-up");
        assert_eq!(saved_key(&dir, &b, "HF_TOKEN"), "plain one");
        assert!(std::fs::read_to_string(dir.join("keys.json")).unwrap().contains("\n \"HF_TOKEN\""), "one space, as Node writes it");
        save_key(&dir, true, &b, "XAI_API_KEY", " ").unwrap();
        assert!(load_keys(&dir).get("XAI_API_KEY").is_none());
        assert_eq!(save_key(&dir, true, &b, "bad name", "x"), Err(KeyNotSaved::BadName));
        // A box that can't be opened refuses while a key would sit plain; with locked secrets off it is written plain.
        let stuck = LockedBox::closed("dpapi", true);
        let e = save_key(&dir, true, &stuck, "NEW_KEY", "v").unwrap_err();
        assert_eq!(e.words(), "Locked secrets can't be opened (Windows (DPAPI, this Windows account only)). Start a new box in Settings, This computer, Locked secrets.");
        assert_eq!(save_key(&dir, true, &LockedBox::closed("", false), "NEW_KEY", "v"), Err(KeyNotSaved::NoBox));
        save_key(&dir, false, &stuck, "NEW_KEY", "v").unwrap();
        assert_eq!(load_keys(&dir)["NEW_KEY"], json!("v"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_key_is_saved_locked_read_back_and_removed() {
        let d = temp("save-key");
        let bx = LockedBox::with_key(KEY, "file");
        let cfg = json!({});
        save_key_cfg(&cfg, &d, &bx, "CALENDAR_LINK_1", "  https://example.invalid/cal.ics ").unwrap();
        let raw = load_keys(&d);
        assert!(is_locked(raw["CALENDAR_LINK_1"].as_str().unwrap()), "{raw:?}");
        assert_eq!(saved_key(&d, &bx, "CALENDAR_LINK_1"), "https://example.invalid/cal.ics");
        // A stuck box writes nothing rather than a plain secret; an already locked value stays as it is.
        let stuck = LockedBox::closed("dpapi", true);
        assert!(save_key_cfg(&cfg, &d, &stuck, "EMAIL_PASSWORD", "made-up").unwrap_err().contains("can't be opened"));
        assert_eq!(key_names(&d), vec!["CALENDAR_LINK_1".to_string()]);
        // Locked secrets switched off: saved plainly.
        save_key_cfg(&json!({ "lockSecrets": false }), &d, &stuck, "EMAIL_PASSWORD", "made-up").unwrap();
        assert_eq!(load_keys(&d)["EMAIL_PASSWORD"], "made-up");
        // An empty value removes it; a bad name is refused.
        save_key_cfg(&cfg, &d, &bx, "CALENDAR_LINK_1", "").unwrap();
        assert!(!load_keys(&d).contains_key("CALENDAR_LINK_1"));
        assert!(save_key_cfg(&cfg, &d, &bx, "bad name", "x").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
