// "Lock my chats and memory" (src/vault.js; part of the passcode lock, off unless it is switched on). While it is on,
// the chats (inn/bob/sessions/*.json) and the memory file with its change log are kept on disk scrambled with
// AES-256-GCM. The data key is made at random once and kept in config.json only wrapped by scrypt(passcode)
// (lock.js wrapKey), so it is in memory only after someone types the passcode, and gone when the app closes.
//
// A scrambled file starts with MAGIC; anything else reads as plain text, so files written before the switch went on
// (or after it went off) still open. While no key is held, a scrambled file can't be read or written: reads and writes
// give `Locked` instead of handing back nothing, so nothing gets written over.
//
// Node keeps one key for the process. Lightsmith keeps one per data folder (each home's own), which is the same for the
// app and lets tests run side by side. Nothing here prints or logs a key or what it opens.

use crate::crypto::{gcm_open, gcm_seal};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// vault.js MAGIC.
pub const MAGIC: &[u8] = b"BOBVAULT1\n";
/// vault.js VaultLocked's words.
pub const LOCKED: &str = "Bob is locked: type the passcode to open your chats and memory.";

/// A scrambled file and no key to open it (Node's VaultLocked), or a key that doesn't open it.
#[derive(Debug, Clone, PartialEq)]
pub struct Locked;

impl std::fmt::Display for Locked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(LOCKED)
    }
}

fn keys() -> &'static Mutex<HashMap<PathBuf, [u8; 32]>> {
    static K: std::sync::OnceLock<Mutex<HashMap<PathBuf, [u8; 32]>>> = std::sync::OnceLock::new();
    K.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The folder this home's key belongs to: the data folder, or the folder of the person who is in (people.rs), whose
/// key is their own.
fn data_dir(cfg: &Value) -> PathBuf {
    crate::people::own_dir_of(cfg)
}

/// vault.js vaultOn: while a person is in, whether they have a passcode of their own; else the owner's lock.
pub fn vault_on(cfg: &Value) -> bool {
    if crate::js::truthy(cfg.get("profileNow")) {
        return cfg.get("profileKeyed") == Some(&Value::Bool(true));
    }
    owner_vault_on(cfg)
}

/// Lock my chats and memory switched on with the passcode lock, whoever is in.
pub fn owner_vault_on(cfg: &Value) -> bool {
    cfg.pointer("/lock/encrypt") == Some(&Value::Bool(true)) && cfg.pointer("/lock/enabled") == Some(&Value::Bool(true))
}

/// vault.js hasKey, for this home.
pub fn has_key(cfg: &Value) -> bool {
    keys().lock().unwrap().contains_key(&data_dir(cfg))
}

/// The homes whose vault was last seen on (by `set_key` or `note`), so a chat save that carries no settings still
/// knows to lock a new file.
fn on_homes() -> &'static Mutex<std::collections::HashSet<PathBuf>> {
    static O: std::sync::OnceLock<Mutex<std::collections::HashSet<PathBuf>>> = std::sync::OnceLock::new();
    O.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

/// Remember whether this home's vault is on (the lock's change and the key's arrival call it).
pub fn note(cfg: &Value) {
    let mut o = on_homes().lock().unwrap();
    if vault_on(cfg) {
        o.insert(data_dir(cfg));
    } else {
        o.remove(&data_dir(cfg));
    }
}

/// vault.js setKey: the key held for this home, or none.
pub fn set_key(cfg: &Value, key: Option<[u8; 32]>) {
    note(cfg);
    let mut k = keys().lock().unwrap();
    match key {
        Some(key) => {
            k.insert(data_dir(cfg), key);
        }
        None => {
            k.remove(&data_dir(cfg));
        }
    }
}

/// The key held for this home (lock-reset.js currentKey: a copy).
pub fn key(cfg: &Value) -> Option<[u8; 32]> {
    keys().lock().unwrap().get(&data_dir(cfg)).copied()
}

// ---- a person's own folder (people.rs) ----

/// Holds a person's key for their folder, or notes that their files are plain (None).
pub fn hold(dir: &Path, key: Option<[u8; 32]>) {
    let (mut k, mut o) = (keys().lock().unwrap(), on_homes().lock().unwrap());
    match key {
        Some(key) => {
            k.insert(dir.to_path_buf(), key);
            o.insert(dir.to_path_buf());
        }
        None => {
            k.remove(dir);
            o.remove(dir);
        }
    }
}

/// The key of this folder leaves memory. Whether its files are kept scrambled stays known, so nothing is written
/// plain there meanwhile.
pub fn forget_key(dir: &Path) {
    keys().lock().unwrap().remove(dir);
}

/// Nothing about this folder is kept any more (its person left, or was removed).
pub fn drop_home(dir: &Path) {
    hold(dir, None);
}

/// A file of this folder, opened with the folder's own key. None when it isn't there or can't be opened.
pub fn read_home(dir: &Path, file: &Path) -> Option<String> {
    let key = keys().lock().unwrap().get(dir).copied();
    unseal_with(&std::fs::read(file).ok()?, key.as_ref()).ok()
}

/// A file of this folder saved whole, scrambled with the folder's own key when `locked`.
pub fn write_home(dir: &Path, locked: bool, file: &Path, text: &str) -> Result<(), WriteErr> {
    let key = keys().lock().unwrap().get(dir).copied();
    let bytes = match (locked, key) {
        (false, _) => text.as_bytes().to_vec(),
        (true, Some(k)) => seal_with(text, &k),
        (true, None) => return Err(WriteErr::Locked),
    };
    save_bytes(file, &bytes).map_err(WriteErr::Io)
}

/// What saving::save_file writes for a file in a chats folder whose home is kept scrambled: every file there is one of
/// vault.js vaultFiles (a chat, its older part, its summary, its pins). None for any other file.
pub(crate) fn chats_bytes(file: &Path, text: &str) -> Option<Result<Vec<u8>, Locked>> {
    let dir = file.parent()?;
    if !dir.ends_with("sessions") || file.extension().is_none_or(|x| x != "json") {
        return None;
    }
    if !on_homes().lock().unwrap().contains(dir.parent()?) && !std::fs::read(file).is_ok_and(|b| is_sealed(&b)) {
        return None;
    }
    Some(bytes_keeping(file, text))
}

/// Random bytes from the operating system (crypto.randomBytes).
pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    if getrandom::getrandom(&mut b).is_err() {
        // No system source answered: fall back to the app's own (never for a key on a working system).
        b = crate::agent::live::random_bytes(n);
    }
    b
}

pub fn is_sealed(buf: &[u8]) -> bool {
    buf.starts_with(MAGIC)
}

/// vault.js seal with a key: MAGIC, a fresh 12-byte IV, the 16-byte tag, then the words.
pub fn seal_with(text: &str, key: &[u8; 32]) -> Vec<u8> {
    let iv: [u8; 12] = random_bytes(12).try_into().unwrap();
    let (body, tag) = gcm_seal(key, &iv, &[], text.as_bytes());
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&iv);
    out.extend_from_slice(&tag);
    out.extend_from_slice(&body);
    out
}

/// vault.js unseal with a key: a plain file's words as they are.
pub fn unseal_with(buf: &[u8], key: Option<&[u8; 32]>) -> Result<String, Locked> {
    let Some(rest) = buf.strip_prefix(MAGIC) else { return Ok(String::from_utf8_lossy(buf).into_owned()) };
    let key = key.ok_or(Locked)?;
    if rest.len() < 28 {
        return Err(Locked);
    }
    let iv: [u8; 12] = rest[..12].try_into().unwrap();
    gcm_open(key, &iv, &[], &rest[28..], &rest[12..28]).map(|p| String::from_utf8_lossy(&p).into_owned()).ok_or(Locked)
}

/// vault.js unseal for a file found by its path only (a chat file): opened with whichever key held opens it.
pub fn unseal_any(buf: &[u8]) -> Result<String, Locked> {
    if !is_sealed(buf) {
        return unseal_with(buf, None);
    }
    let held: Vec<[u8; 32]> = keys().lock().unwrap().values().copied().collect();
    held.iter().find_map(|k| unseal_with(buf, Some(k)).ok()).ok_or(Locked)
}

/// A file that is scrambled now is saved scrambled again, with the key that opens it (the chat saves, which don't
/// carry the settings). Plain otherwise. Err when it is scrambled and no key held opens it: nothing is written then.
/// A new chat file in a home whose vault is on is saved scrambled with that home's key (a chat file sits in
/// <data>/sessions/); with the vault on and no key held, nothing is written.
pub fn bytes_keeping(file: &Path, text: &str) -> Result<Vec<u8>, Locked> {
    let old = std::fs::read(file).ok();
    if let Some(old) = old.as_ref().filter(|o| is_sealed(o)) {
        let held: Vec<[u8; 32]> = keys().lock().unwrap().values().copied().collect();
        return held.iter().find(|k| unseal_with(old, Some(k)).is_ok()).map(|k| seal_with(text, k)).ok_or(Locked);
    }
    let home = file.parent().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default();
    if on_homes().lock().unwrap().contains(&home) {
        let key = keys().lock().unwrap().get(&home).copied();
        return key.map(|k| seal_with(text, &k)).ok_or(Locked);
    }
    Ok(text.as_bytes().to_vec())
}

/// A chat's file (its messages, older part, summary or pins) saved whole, scrambled when `bytes_keeping` says so.
/// Nothing is written over a file no key held opens.
pub fn save_keeping(file: &Path, text: &str) -> Result<(), WriteErr> {
    let bytes = bytes_keeping(file, text).map_err(|_| WriteErr::Locked)?;
    save_bytes(file, &bytes).map_err(WriteErr::Io)
}

/// The vault is on and no passcode has been typed: nothing of the chats or the memory can be read or written.
pub fn shut(cfg: &Value) -> bool {
    vault_on(cfg) && !has_key(cfg)
}

/// vault.js unseal with the key held for this home.
pub fn unseal(cfg: &Value, buf: &[u8]) -> Result<String, Locked> {
    unseal_with(buf, key(cfg).as_ref())
}

/// vault.js readText: Ok(None) when the file isn't there, Err when it is scrambled and can't be opened.
pub fn read_text(cfg: &Value, file: &Path) -> Result<Option<String>, Locked> {
    let Ok(buf) = std::fs::read(file) else { return Ok(None) };
    unseal(cfg, &buf).map(Some)
}

/// The bytes writeText puts on disk: scrambled while the vault is on.
fn bytes_for(cfg: &Value, text: &str) -> Result<Vec<u8>, Locked> {
    if !vault_on(cfg) {
        return Ok(text.as_bytes().to_vec());
    }
    key(cfg).map(|k| seal_with(text, &k)).ok_or(Locked)
}

/// saving.js saveFile with bytes: a temp file, then a rename, as `saving::save_file` does (a save inside a chat turn
/// is one of the turn's changes).
pub fn save_bytes(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = file.with_file_name(format!("{name}.{}-{n}-vault.bob-tmp", std::process::id()));
    crate::agent::turn_changes::before_change(file);
    std::fs::write(&tmp, bytes)?;
    if let Err(e) = std::fs::rename(&tmp, file) {
        let copied = std::fs::copy(&tmp, file).map(|_| ());
        let _ = std::fs::remove_file(&tmp);
        copied.map_err(|_| e)?;
    }
    crate::agent::turn_changes::after_change(file);
    Ok(())
}

#[derive(Debug)]
pub enum WriteErr {
    Locked,
    Io(std::io::Error),
}

impl std::fmt::Display for WriteErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WriteErr::Locked => f.write_str(LOCKED),
            WriteErr::Io(e) => write!(f, "{e}"),
        }
    }
}

/// vault.js writeText: saved whole, scrambled while the vault is on.
pub fn write_text(cfg: &Value, file: &Path, text: &str) -> Result<(), WriteErr> {
    let bytes = bytes_for(cfg, text).map_err(|_| WriteErr::Locked)?;
    save_bytes(file, &bytes).map_err(WriteErr::Io)
}

/// vault.js appendText: a plain file with the vault off is added to; otherwise the whole file is opened and saved
/// again (scrambled while the vault is on).
pub fn append_text(cfg: &Value, file: &Path, text: &str) -> Result<(), WriteErr> {
    let old = std::fs::read(file).ok();
    if !vault_on(cfg) && !old.as_deref().is_some_and(is_sealed) {
        crate::agent::turn_changes::before_change(file);
        if let Some(d) = file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let r = std::fs::OpenOptions::new().create(true).append(true).open(file).and_then(|mut h| std::io::Write::write_all(&mut h, text.as_bytes()));
        crate::agent::turn_changes::after_change(file);
        return r.map_err(WriteErr::Io);
    }
    let before = match old {
        Some(b) => unseal(cfg, &b).map_err(|_| WriteErr::Locked)?,
        None => String::new(),
    };
    write_text(cfg, file, &format!("{before}{text}"))
}

/// vault.js vaultFiles: every chat file and the memory file with its change log.
pub fn vault_files(cfg: &Value) -> Vec<PathBuf> {
    let dir = data_dir(cfg).join("sessions");
    let mut out: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect())
        .unwrap_or_default();
    // readdirSync order is the folder's; sorted here so a run is the same everywhere.
    out.sort();
    let mem = cfg.get("memoryFile").and_then(Value::as_str).unwrap_or("");
    if !mem.is_empty() {
        let mem = PathBuf::from(mem);
        let log = mem.parent().map(|d| d.join("memory-changes.jsonl"));
        if mem.exists() {
            out.push(mem);
        }
        if let Some(l) = log.filter(|l| l.exists()) {
            out.push(l);
        }
    }
    out
}

/// vault.js convertAll: every file scrambled (on) or plain (off). Needs the key. How many files changed.
pub fn convert_all(cfg: &Value, on: bool) -> Result<usize, String> {
    let key = key(cfg).ok_or_else(|| LOCKED.to_string())?;
    let mut n = 0;
    for f in vault_files(cfg) {
        let buf = std::fs::read(&f).map_err(|e| e.to_string())?;
        if is_sealed(&buf) == on {
            continue;
        }
        let text = unseal_with(&buf, Some(&key)).map_err(|_| "Unsupported state or unable to authenticate data".to_string())?;
        let out = if on { seal_with(&text, &key) } else { text.into_bytes() };
        save_bytes(&f, &out).map_err(|e| e.to_string())?;
        n += 1;
    }
    Ok(n)
}

/// lock.js unwrapKey with the passcode lock's salt and wrapped key from the settings: the data key when the passcode
/// is right.
pub fn unwrap(cfg: &Value, code: &str) -> Option<[u8; 32]> {
    let salt = cfg.pointer("/lock/salt").and_then(Value::as_str).unwrap_or("");
    let wrapped = cfg.pointer("/lock/wrapped").and_then(Value::as_str).unwrap_or("");
    crate::secret_box::unwrap_key(code, salt, wrapped).ok().flatten()
}

/// lock.js wrapKey: the data key locked with scrypt(passcode, salt), a fresh salt and IV. (salt, wrapped) as base64.
pub fn wrap(code: &str, data_key: &[u8; 32]) -> (String, String) {
    let salt = random_bytes(16);
    let kek: [u8; 32] = crate::crypto::scrypt(code.as_bytes(), &salt, 1 << 14, 8, 1, 32).try_into().unwrap();
    let iv: [u8; 12] = random_bytes(12).try_into().unwrap();
    let (ct, tag) = gcm_seal(&kek, &iv, &[], data_key);
    let mut b = iv.to_vec();
    b.extend_from_slice(&tag);
    b.extend_from_slice(&ct);
    (crate::voice::base64(&salt), crate::voice::base64(&b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn home(tag: &str) -> (PathBuf, Value) {
        let d = std::env::temp_dir().join(format!("ls-vault-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sessions")).unwrap();
        let cfg = json!({ "dataDir": d.to_string_lossy(), "memoryFile": d.join("bob-memory.md").to_string_lossy(), "lock": { "enabled": true, "encrypt": true } });
        (d, cfg)
    }

    #[test]
    fn a_scrambled_file_opens_only_with_its_key() {
        let (d, cfg) = home("open");
        let f = d.join("bob-memory.md");
        // No key: nothing is written, and nothing is read as empty.
        assert!(matches!(write_text(&cfg, &f, "- a\n"), Err(WriteErr::Locked)));
        assert!(!f.exists());
        set_key(&cfg, Some([3u8; 32]));
        write_text(&cfg, &f, "- a\n").unwrap();
        let raw = std::fs::read(&f).unwrap();
        assert!(is_sealed(&raw) && !String::from_utf8_lossy(&raw).contains("- a"));
        append_text(&cfg, &f, "- b\n").unwrap();
        assert_eq!(read_text(&cfg, &f).unwrap().as_deref(), Some("- a\n- b\n"));
        assert_eq!(unseal_with(&std::fs::read(&f).unwrap(), Some(&[4u8; 32])), Err(Locked));
        set_key(&cfg, None);
        assert_eq!(read_text(&cfg, &f), Err(Locked));
        assert!(matches!(append_text(&cfg, &f, "- c\n"), Err(WriteErr::Locked)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn switching_converts_every_chat_and_the_memory_file() {
        let (d, mut cfg) = home("convert");
        std::fs::write(d.join("sessions").join("main.json"), "[]").unwrap();
        std::fs::write(d.join("bob-memory.md"), "- a\n").unwrap();
        std::fs::write(d.join("memory-changes.jsonl"), "{}\n").unwrap();
        assert!(convert_all(&cfg, true).is_err());
        set_key(&cfg, Some([9u8; 32]));
        assert_eq!(convert_all(&cfg, true), Ok(3));
        assert_eq!(convert_all(&cfg, true), Ok(0));
        assert!(is_sealed(&std::fs::read(d.join("sessions").join("main.json")).unwrap()));
        cfg["lock"]["encrypt"] = json!(false);
        assert_eq!(convert_all(&cfg, false), Ok(3));
        assert_eq!(std::fs::read_to_string(d.join("bob-memory.md")).unwrap(), "- a\n");
        // With the vault off, an add to a plain file stays plain.
        append_text(&cfg, &d.join("bob-memory.md"), "- b\n").unwrap();
        assert_eq!(std::fs::read_to_string(d.join("bob-memory.md")).unwrap(), "- a\n- b\n");
        set_key(&cfg, None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_chat_in_a_locked_home_is_saved_locked() {
        let (d, cfg) = home("newchat");
        let f = d.join("sessions").join("new.json");
        set_key(&cfg, Some([8u8; 32]));
        let b = bytes_keeping(&f, "[]").unwrap();
        assert!(is_sealed(&b));
        assert_eq!(unseal_any(&b).as_deref(), Ok("[]"));
        set_key(&cfg, None);
        // Still on, no key: nothing to write with.
        assert_eq!(bytes_keeping(&f, "[]"), Err(Locked));
        let mut off = cfg.clone();
        off["lock"]["encrypt"] = json!(false);
        note(&off);
        assert_eq!(bytes_keeping(&f, "[]").unwrap(), b"[]".to_vec());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_wrapped_key_opens_with_its_passcode_only() {
        let (salt, wrapped) = wrap("open sesame", &[5u8; 32]);
        let cfg = json!({ "lock": { "salt": salt, "wrapped": wrapped } });
        assert_eq!(unwrap(&cfg, "open sesame"), Some([5u8; 32]));
        assert_eq!(unwrap(&cfg, "open sesame!"), None);
    }
}
