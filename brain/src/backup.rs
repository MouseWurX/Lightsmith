// Back up and move (Bob's backup.js and backup-apply.js; Settings, This computer).
//
// One zip holds what makes this home yours: chats, settings, memory, notes, the tools the assistant made and the list
// of things it made (the list, not the pictures). Models, engines and programs are never in it: they download again.
//   - Keys and passcodes go in only when they are ticked, and then only locked with a passcode typed for the backup
//     (AES-256-GCM, the key from scrypt). An automatic backup never has them.
//   - A restore never writes over files in use: they wait in inn/restore-waiting and go in at the next start
//     (`apply_waiting`), and what they replace is kept in inn/archive/before restore <date>.
//   - Whatever opens a door, costs money or lets the assistant act alone comes back switched off: phone access,
//     Discord, Telegram, rented and cloud models, Hands, repositories, scheduled jobs and the automatic backup.
//
// The zip, its list (bob-backup.json) and the locked keys (keys.locked) are Bob's own formats, so a backup made by Bob
// restores here and one made here restores in Bob.

use crate::js::{self, get, truthy};
use crate::secret_box::{key_name_ok, LockedBox};
use crate::zip::{self, ZipIn};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf, MAIN_SEPARATOR};

const FORMAT: f64 = 1.0;
const MANIFEST: &str = "bob-backup.json";
const SECRETS: &str = "keys.locked";
const DOORS: &str = "doors.json";
pub const MIN_PASSCODE: usize = 8;

/// One thing a backup can hold. Paths are inside the inn folder; "/" at the end means the whole folder.
pub struct Part {
    pub id: &'static str,
    pub label: &'static str,
    pub what: &'static str,
    paths: &'static [&'static str],
}

pub const PARTS: &[Part] = &[
    Part { id: "chats", label: "Chats", what: "Every chat, its summary and which ones are pinned.", paths: &["bob/sessions/", "bob/sessions-cleared.json", "bob/chat-summaries.json", "bob/topics.json", "bob/housekeeping.json", "bob/my-tests.jsonl"] },
    Part { id: "settings", label: "Settings", what: "Everything set in Settings, check-ins, reminders, scheduled jobs, routines, connected apps and the voice sample.", paths: &["bob/settings.json", "saved-prompts.json", "bob/chat-presets.json", "bob/chat-hats.json", "bob/chat-start/", "bob/schedules.json", "bob/routines/", "bob/page-watches.json", "bob/reminders.json", "bob/checkins.json", "bob/mcp-servers.json", "bob/blender-3d.json", "bob/hands-recipes.json", "bob/clan.json", "bob/about-me.md", "bob/backstory.md", "bob/equip-plan.json", "voices/"] },
    Part { id: "memory", label: "Memory", what: "What the assistant remembers about you, its how-tos, the notice board and the logbook.", paths: &["bob-memory.md", "memory-changes.jsonl", "bob/memory-vectors.json", "bob/forgotten-memories.md", "bob/howtos.json", "notice-board.md", "logbook.md", "archive/"] },
    Part { id: "notes", label: "Notes and records", what: "Quick notes, weekly digests and the records kept for you.", paths: &["quick-notes.md", "digests/", "ledger/"] },
    Part { id: "tools", label: "Made tools", what: "The small tools the assistant wrote. They come back switched off until you approve them again.", paths: &["tools/"] },
    Part { id: "made", label: "List of made things", what: "The list of pictures, clips and songs (names, dates, song words). The files themselves stay where they are: copy that folder yourself.", paths: &["bob/made.json"] },
];

/// Files that are never in a backup: caches, logs of runs, what this computer works out again, copies kept for undo,
/// and what is locked to this computer. Only those that sit inside a part's folders matter to `part_of`; the rest are
/// named so that nothing is left out by accident (backup.js NOT_BACKED_UP).
const NOT_BACKED_UP: &[&str] = &[
    "bob/update-status.json", "bob/update-launch-log.txt", "bob/github-update/", "bob/catalog-latest.json",
    "bob/model-scan.json", "bob/tidy-backups/", "bob/tool-results/", "bob/backups/", "bob/trash/", "bob/thumbs/",
    "bob/voice-samples/", "bob/speed-tests.json", "bob/speed-log.json", "bob/card-seen.json", "bob/load-times.json",
    "bob/selftools.json", "bob/quarantine.json", "bob/lab/", "bob/hands-runs.json", "bob/hands-journal.json",
    "bob/downloads.json", "bob/queue.json", "bob/housekeeping-runs.json", "bob/electron/", "bob/doc-index.json",
    "bob/digest.json", "bob/tool-group-vectors.json", "bob/receipts/", "bob/claude-door.json", "bob/tool-packs.json",
    "tool-packs/", "bob/sd-server-args.txt", "bob/backup-state.json", "bob/restore-result.json",
    "bob/seeded-brains.json", "bob/keys.json", "bob/bob-net-link-keys.json", "bob/monitoring-log/", "bob/bin/",
    "bob/sandbox-tmp/", "bob/net-log.jsonl", "bob/net-log.jsonl.1", "bob/saved-formats.json", "bob/turn-changes/",
    "bob/running.json", "bob/crash-reports/", "bob/before-safe-start.json", "bob/settings-undo.json",
    "bob/weekly.json", "bob/chat-places/", "bob/conductor/", "bob/tool-errors.json", "bob/amnesia/",
    "bob/brain-files.json", "bob/engine-care.json", "bob/engine-care-beside.json", "bob/bob-net-outbox.json",
    "bob/bob-net-inbox.json", "bob/spare-keys.json", "bob/coding-agents.json", "bob/agent-accounts/",
    "bob/agent-tasks/", "bob/agent-ask.mjs", "bob/hot-experts/", "bob/honesty.json", "bob/search-backup-count.json",
    "bob/spending.json", "profiles/", "painter/", "references/", "workshop/", "own-code/", "documents/",
    "tools/_scratch/", "tools/_pyscratch/", "restore-waiting/", "restore-waiting.new/",
];

fn under(rel: &str, p: &str) -> bool {
    if p.ends_with('/') {
        rel.starts_with(p)
    } else {
        rel == p
    }
}

fn skipped(rel: &str) -> bool {
    rel.starts_with("bob/secret-box") || NOT_BACKED_UP.iter().any(|p| under(rel, p))
}

/// The part a file belongs to (its path inside the inn folder), or "".
fn part_of(rel: &str) -> &'static str {
    if skipped(rel) {
        return "";
    }
    PARTS.iter().find(|part| part.paths.iter().any(|p| under(rel, p))).map(|p| p.id).unwrap_or("")
}

fn dir_of(cfg: &Value, k: &str) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, k)))
}

fn rel_of(inn: &Path, abs: &Path) -> String {
    abs.strip_prefix(inn).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")).unwrap_or_default()
}

/// The files for the parts asked for, as zip entries named inn/<path>, and how many each part has.
fn backup_files(inn: &Path, parts: &[String]) -> (Vec<ZipIn>, Map<String, Value>) {
    let inn = js::resolve(inn);
    let (mut out, mut counts) = (Vec::new(), Map::new());
    for part in PARTS.iter().filter(|p| parts.iter().any(|x| x == p.id)) {
        let mut n = 0;
        for p in part.paths {
            let abs = p.split('/').filter(|s| !s.is_empty()).fold(inn.clone(), |d, s| d.join(s));
            if !abs.exists() {
                continue;
            }
            let skip = |a: &Path| skipped(&format!("{}{}", rel_of(&inn, a), if a.is_dir() { "/" } else { "" }));
            for mut e in zip::collect(&[abs], &inn, &skip) {
                if !e.dir {
                    e.name = format!("inn/{}", e.name);
                    out.push(e);
                    n += 1;
                }
            }
        }
        counts.insert(part.id.into(), json!(n));
    }
    (out, counts)
}

// ---------------------------------------------------------------- doors (config.json) and keys

/// Every passcode, token or key field taken out: they only travel in the locked part.
fn without_secrets(v: &Value, depth: usize) -> Value {
    match v {
        _ if depth > 10 => v.clone(),
        Value::Array(a) => a.iter().map(|x| without_secrets(x, depth + 1)).collect(),
        Value::Object(o) => Value::Object(o.iter().filter(|(k, _)| !crate::config::SECRET_FIELDS.contains(&k.as_str())).map(|(k, x)| (k.clone(), without_secrets(x, depth + 1))).collect()),
        _ => v.clone(),
    }
}

/// config.json's Discord and Telegram settings, with every switch that opens the door set off.
fn doors_of(raw: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, off) in [("discord", &["enabled", "dmEnabled"][..]), ("telegram", &["enabled"][..])] {
        if let Some(v) = raw.get(k).filter(|v| v.is_object()) {
            let mut v = without_secrets(v, 0);
            for s in off {
                v[*s] = json!(false);
            }
            out.insert(k.into(), v);
        }
    }
    out
}

/// The keys this computer has: { keys: { NAME: value }, phonePasscode, mcpEnv: { app id: { NAME: value } } }. Kept in
/// memory only for as long as the backup or the count takes; never logged.
fn gather_keys(cfg: &Value, m: &crate::Machine, bx: &LockedBox) -> Value {
    let data = dir_of(cfg, "dataDir");
    let mut keys = Map::new();
    for k in crate::app::key_names_here(cfg) {
        let mut v = js::trim(&crate::rooms::rent_key(cfg, m, bx, &k)).to_string();
        if v.is_empty() {
            v = js::trim(&crate::secret_box::saved_key(&data, bx, &k)).to_string();
        }
        if !v.is_empty() && js::len16(&v) <= 4096 && !v.contains(['\r', '\n', '\0']) {
            keys.insert(k, json!(v));
        }
    }
    // The phone passcode, as config.json holds it, opened (the settings in memory leave secrets out).
    let raw = js::read_json(&dir_of(cfg, "configFile")).unwrap_or(Value::Null);
    let phone = match raw.pointer("/remote/passcode") {
        Some(Value::String(p)) if !p.is_empty() => bx.open(p),
        x => js::string_or_empty(x),
    };
    let phone = if js::len16(&phone) >= 6 && !phone.starts_with(crate::secret_box::PREFIX) { phone } else { String::new() };
    let mut apps = Map::new();
    if let Some(Value::Array(servers)) = js::read_json(&data.join("mcp-servers.json")).as_ref().and_then(|j| j.get("servers")) {
        for sv in servers {
            let (Some(id), Some(env)) = (sv.get("id").and_then(Value::as_str), sv.get("env").filter(|e| e.is_object() || e.is_array())) else { continue };
            let opened = crate::secret_box::open_copy(env, bx, true);
            let kept: Map<String, Value> = js::spread(Some(&opened)).into_iter().filter(|(_, v)| v.as_str().is_some_and(|s| !s.is_empty())).collect();
            if !kept.is_empty() {
                apps.insert(id.into(), Value::Object(kept));
            }
        }
    }
    json!({ "keys": keys, "phonePasscode": phone, "mcpEnv": apps })
}

fn count_keys(g: &Value) -> usize {
    let len = |v: &Value| v.as_object().map_or(0, Map::len);
    len(&g["keys"]) + usize::from(g["phonePasscode"] != "") + g["mcpEnv"].as_object().map_or(0, |a| a.values().map(len).sum())
}

/// How many keys and passcodes this computer has for a backup.
pub fn keys_here(cfg: &Value, m: &crate::Machine, bx: &LockedBox) -> usize {
    count_keys(&gather_keys(cfg, m, bx))
}

fn b64(b: &[u8]) -> String {
    crate::refs::base64(b)
}

/// The keys locked with the passcode typed for this backup (backup.js lock).
fn lock_keys(v: &Value, passcode: &str) -> Result<Vec<u8>, String> {
    if js::len16(passcode) < MIN_PASSCODE {
        return Err(format!("The passcode needs at least {MIN_PASSCODE} characters."));
    }
    let n = 1usize << 15;
    let (salt, iv) = (crate::vault::random_bytes(16), crate::vault::random_bytes(12));
    let key: [u8; 32] = crate::crypto::scrypt(passcode.as_bytes(), &salt, n, 8, 1, 32).try_into().map_err(|_| "The keys couldn't be locked.")?;
    let nonce: [u8; 12] = iv.clone().try_into().map_err(|_| "The keys couldn't be locked.")?;
    let (data, tag) = crate::crypto::gcm_seal(&key, &nonce, &[], v.to_string().as_bytes());
    let out = json!({ "kind": "bob-locked-keys", "v": 1, "cipher": "aes-256-gcm", "kdf": { "name": "scrypt", "N": n, "r": 8, "p": 1, "salt": b64(&salt) }, "iv": b64(&iv), "tag": b64(&tag), "data": b64(&data) });
    Ok(out.to_string().into_bytes())
}

/// The keys opened again. Its settings are checked first, so a made-up file can't ask for endless work.
fn open_keys(buf: &[u8], passcode: &str) -> Result<Value, String> {
    let j: Value = serde_json::from_slice(buf).map_err(|_| "The locked keys in that backup are damaged.")?;
    let (n, r, p) = (js::number(j.pointer("/kdf/N")), js::number(j.pointer("/kdf/r")), js::number(j.pointer("/kdf/p")));
    let known = j["kind"] == "bob-locked-keys" && j["cipher"] == "aes-256-gcm" && j["kdf"]["name"] == "scrypt" && [10, 12, 14, 15, 16, 17].iter().any(|e| n == (1u32 << e) as f64) && r == 8.0 && [1.0, 2.0, 3.0, 4.0].contains(&p);
    if !known {
        return Err("The locked keys in that backup are in a format this version doesn't know.".into());
    }
    let part = |v: &Value| crate::crypto::base64_decode(v.as_str().unwrap_or(""));
    let wrong = || "That passcode doesn't open the keys in this backup.".to_string();
    let key: [u8; 32] = crate::crypto::scrypt(passcode.as_bytes(), &part(&j["kdf"]["salt"]), n as usize, 8, p as usize, 32).try_into().map_err(|_| wrong())?;
    let iv: [u8; 12] = part(&j["iv"]).try_into().map_err(|_| wrong())?;
    let tag = part(&j["tag"]);
    if tag.len() != 16 {
        return Err(wrong());
    }
    let plain = crate::crypto::gcm_open(&key, &iv, &[], &part(&j["data"]), &tag).ok_or_else(wrong)?;
    serde_json::from_slice(&plain).map_err(|_| wrong())
}

// ---------------------------------------------------------------- making a backup

/// The computer's own time as a file name has it: 2026-12-22 1405.
fn stamp(m: &crate::Machine, now: f64) -> String {
    let l = crate::days::split(now as i64, (m.local_offset)(now as i64));
    format!("{:04}-{:02}-{:02} {:02}{:02}", l.y, l.mo + 1, l.d, l.h, l.mi)
}

const AUTO: &str = " (automatic)";

/// Whether this is the name of an automatic backup this app made ("Lightsmith backup 2026-12-22 1405 (automatic).zip",
/// with a number when two fell in one minute). Only those are ever removed.
fn is_auto_name(name: &str) -> bool {
    let Some(mid) = name.strip_prefix("Lightsmith backup ").and_then(|n| n.strip_suffix(".zip")).and_then(|n| n.strip_suffix(AUTO)) else { return false };
    let b = mid.as_bytes();
    let day = b.len() >= 15 && b[..15].iter().enumerate().all(|(i, c)| match i { 4 | 7 => *c == b'-', 10 => *c == b' ', _ => c.is_ascii_digit() });
    day && (b.len() == 15 || (b[15] == b' ' && b.len() > 16 && b[16..].iter().all(u8::is_ascii_digit)))
}

/// The models in use, by file name, so the new computer can say which to download again.
fn model_names(cfg: &Value) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for v in cfg.get("models").and_then(Value::as_object).into_iter().flat_map(|o| o.values()).filter_map(Value::as_str) {
        let n = js::trim(v).rsplit(['/', '\\']).next().unwrap_or("").to_string();
        if !n.is_empty() && !names.contains(&n) {
            names.push(n);
        }
    }
    names.truncate(40);
    names
}

/// What to put in a backup.
#[derive(Default)]
pub struct Want {
    pub parts: Vec<String>,
    /// The passcode the keys are locked with, when they go in.
    pub keys: Option<String>,
    pub auto: bool,
}

pub fn all_parts() -> Vec<String> {
    PARTS.iter().map(|p| p.id.to_string()).collect()
}

fn owner_only(cfg: &Value) -> Result<(), String> {
    if truthy(cfg.get("profileNow")) {
        return Err(crate::people::OWNER_ONLY_BACKUP.into());
    }
    Ok(())
}

/// makeBackup: the zip written into `folder`: { file, files, bytes, counts, keys, lockedChats }.
pub fn make(b: &Brain, folder: &str, want: &Want, now: f64) -> Result<Value, String> {
    let cfg = b.cfg();
    owner_only(&cfg)?;
    if folder.is_empty() {
        return Err("Pick a folder for the backup.".into());
    }
    let (dir, inn) = (js::resolve(Path::new(folder)), dir_of(&cfg, "innDir"));
    if crate::computer_routes::is_inside_dir(&js::ps(&inn), &js::ps(&dir)) {
        return Err(INSIDE.into());
    }
    if !dir.is_dir() {
        return Err(format!("{} can't be found. Is the drive plugged in?", js::ps(&dir)));
    }
    if want.keys.as_ref().is_some_and(|p| js::len16(p) < MIN_PASSCODE) {
        return Err(format!("Type a passcode of at least {MIN_PASSCODE} characters to lock the keys."));
    }
    let parts: Vec<String> = all_parts().into_iter().filter(|p| want.parts.contains(p)).collect();
    if parts.is_empty() && want.keys.is_none() {
        return Err("Choose at least one thing to back up.".into());
    }
    let (mut entries, counts) = backup_files(&inn, &parts);
    // Connected apps go in with their environment values blanked; the values only travel in the locked part.
    for e in entries.iter_mut().filter(|e| e.name == "inn/bob/mcp-servers.json") {
        let mut j = js::read_json(&e.abs).unwrap_or(json!({ "servers": [] }));
        for sv in j.get_mut("servers").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(env) = sv.get_mut("env") {
                match env {
                    Value::Object(o) => o.values_mut().for_each(|v| *v = json!("")),
                    _ => *env = json!({}),
                }
            }
        }
        e.data = Some(crate::saving::spaced(&j, 1).into_bytes());
    }
    // Chats locked with Lock my chats and memory go in as they are: only this computer's passcode opens them.
    let locked = entries.iter().any(|e| (e.name.starts_with("inn/bob/sessions/") || e.name == "inn/bob-memory.md") && is_sealed_file(&e.abs));
    let extra = |name: &str, data: Vec<u8>| ZipIn { abs: PathBuf::new(), name: name.into(), dir: false, size: data.len() as u64, mtime: now, data: Some(data) };
    let mut head = Vec::new();
    if parts.iter().any(|p| p == "settings") {
        let doors = doors_of(&js::read_json(&dir_of(&cfg, "configFile")).unwrap_or(Value::Null));
        if !doors.is_empty() {
            head.push(extra(DOORS, crate::saving::spaced(&Value::Object(doors), 1).into_bytes()));
        }
    }
    let mut key_count = 0;
    if let Some(pass) = want.keys.as_ref().filter(|_| !want.auto) {
        let g = gather_keys(&cfg, &b.machine, &b.locked_box());
        key_count = count_keys(&g);
        if key_count == 0 {
            return Err("There are no keys or passcodes on this computer to back up. Untick Keys and passcodes.".into());
        }
        head.push(extra(SECRETS, lock_keys(&g, pass)?));
    }
    let list = json!({
        "kind": "bob-backup", "format": 1, "made": js::iso_time(now), "version": env!("CARGO_PKG_VERSION"), "auto": want.auto,
        "platform": b.machine.platform, "from": { "innDir": js::ps(&inn), "agentDir": js::string_or_empty(get(&cfg, "agentDir")) },
        "parts": parts, "counts": counts, "keys": key_count > 0, "keyCount": key_count, "brains": model_names(&cfg)
    });
    let files = entries.len();
    let mut all = vec![extra(MANIFEST, crate::saving::spaced(&list, 1).into_bytes())];
    all.extend(head);
    all.extend(entries);
    let end = if want.auto { AUTO } else { "" };
    let name = format!("Lightsmith backup {}", stamp(&b.machine, now));
    let mut file = dir.join(format!("{name}{end}.zip"));
    let mut i = 2;
    while file.exists() {
        file = dir.join(format!("{name} {i}{end}.zip"));
        i += 1;
    }
    zip::write_zip(&file, &all, &b.machine.local_offset)?;
    let bytes = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
    Ok(json!({ "file": js::ps(&file), "files": files, "bytes": bytes, "counts": counts, "keys": key_count, "lockedChats": locked }))
}

pub const INSIDE: &str = "Pick a folder outside Lightsmith's own data folder, so a backup never ends up inside the next one.";

fn is_sealed_file(f: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 10];
    std::fs::File::open(f).and_then(|mut f| f.read_exact(&mut head)).is_ok() && crate::vault::is_sealed(&head)
}

/// The oldest automatic backups in `folder` beyond `keep` are removed. How many went.
fn prune_auto(folder: &Path, keep: usize) -> usize {
    let mut names: Vec<String> = std::fs::read_dir(folder).map(|r| r.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| is_auto_name(n)).collect()).unwrap_or_default();
    names.sort();
    let gone = &names[..names.len().saturating_sub(keep)];
    gone.iter().filter(|n| std::fs::remove_file(folder.join(n)).is_ok()).count()
}

// ---------------------------------------------------------------- reading one

/// One named entry's bytes, up to 64 MB (the list and the locked keys are small).
fn entry(file: &Path, entries: &[zip::Entry], name: &str) -> Option<Vec<u8>> {
    entries.iter().find(|e| e.name == name && e.usize <= 64 * 1024 * 1024).and_then(|e| zip::read_entry(file, e).ok())
}

/// readBackup: what a backup holds, for the restore card. Err for anything that isn't a backup.
pub fn read(file: &str) -> Result<Value, String> {
    let f = js::resolve(Path::new(file));
    if file.is_empty() || !f.is_file() {
        return Err("That file can't be found.".into());
    }
    let (entries, _) = zip::read_list(&f)?;
    let Some(buf) = entry(&f, &entries, MANIFEST) else { return Err("That zip isn't a Lightsmith or Bob backup (it has no bob-backup.json).".into()) };
    let m: Value = serde_json::from_slice(&buf).map_err(|_| "That backup's list is damaged.")?;
    if m["kind"] != "bob-backup" {
        return Err("That zip isn't a Lightsmith or Bob backup.".into());
    }
    if js::number(m.get("format")) > FORMAT {
        return Err("That backup was made by a newer version. Update this one first, then restore it.".into());
    }
    let mut n: std::collections::HashMap<&str, usize> = Default::default();
    for e in entries.iter().filter(|e| !e.dir && !e.link) {
        let part = e.name.strip_prefix("inn/").map(part_of).unwrap_or("");
        if !part.is_empty() {
            *n.entry(part).or_default() += 1;
        }
    }
    let parts: Vec<&str> = PARTS.iter().map(|p| p.id).filter(|p| n.contains_key(p)).collect();
    let counts: Map<String, Value> = parts.iter().map(|p| (p.to_string(), json!(n[p]))).collect();
    let has = |name: &str| entries.iter().any(|e| e.name == name);
    let s = |k: &str| js::string_or_empty(m.get(k));
    let brains: Vec<Value> = js::concat_list(m.get("brains")).into_iter().filter(Value::is_string).take(40).collect();
    Ok(json!({
        "file": js::ps(&f), "made": s("made"), "version": s("version"), "auto": m["auto"] == true, "platform": s("platform"),
        "parts": parts, "counts": counts, "keys": has(SECRETS), "doors": has(DOORS), "brains": brains,
        "from": if m["from"].is_object() { m["from"].clone() } else { json!({}) }
    }))
}

// ---------------------------------------------------------------- restoring

/// rebase: a path saved on the old computer, moved to the same place under the new one's folders. Any other text stays.
fn rebase(value: &str, pairs: &[(String, String)], sep: char) -> Option<String> {
    for (from, to) in pairs {
        let b = from.as_bytes();
        let win = from.starts_with("\\\\") || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/'));
        let same = |s: &str| if win { s.to_lowercase().replace('/', "\\") } else { s.to_string() };
        let base = from.trim_end_matches(['/', '\\']);
        let Some(head) = value.get(..base.len()) else { continue };
        let rest = &value[base.len()..];
        let ends = rest.is_empty() || rest.starts_with('/') || (win && rest.starts_with('\\'));
        if same(head) != same(base) || !ends {
            continue;
        }
        let mut out = to.trim_end_matches(['/', '\\']).to_string();
        for p in rest.split(['/', '\\']).filter(|p| !p.is_empty()) {
            out.push(sep);
            out.push_str(p);
        }
        return Some(out);
    }
    None
}

fn rebase_json(v: &mut Value, pairs: &[(String, String)]) {
    match v {
        Value::String(s) => {
            if let Some(n) = rebase(s, pairs, MAIN_SEPARATOR) {
                *s = n;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| rebase_json(x, pairs)),
        Value::Object(o) => o.values_mut().for_each(|x| rebase_json(x, pairs)),
        _ => {}
    }
}

/// safeSettings: everything that opens a door, costs money or lets the assistant act alone goes back to off, and this
/// computer's own hardware settings stay out.
fn safe_settings(s: &mut Value) {
    let Some(o) = s.as_object_mut() else { return };
    for k in ["hands", "selfWork", "autostart", "gpuVramGB", "gamingCard", "apuHoldbackGB"] {
        o.shift_remove(k);
    }
    if let Some(r) = o.get_mut("rentals").filter(|r| r.is_object()) {
        r["enabled"] = json!({});
        r["current"] = json!("");
    }
    if let Some(h) = o.get_mut("cloudHelpers").and_then(Value::as_object_mut) {
        for v in h.values_mut() {
            if !v.is_object() {
                *v = json!({});
            }
            v["enabled"] = json!(false);
        }
    }
    for k in ["labForgeStart", "labConsole"] {
        if truthy(o.get(k)) {
            o.insert(k.into(), json!(false));
        }
    }
    if let Some(b) = o.get_mut("backup").filter(|b| b.is_object()) {
        b["auto"] = json!(false);
    }
}

fn schedules_off(v: &mut Value) {
    let list = if v.is_array() { Some(v) } else { v.get_mut("list") };
    for e in list.and_then(Value::as_array_mut).into_iter().flatten().filter(|e| e.is_object()) {
        e["enabled"] = json!(false);
    }
}

/// restoreApps: each connected app's environment values come from the locked part when it was opened, locked again with
/// this computer's box. One that can't be locked here is left empty. `notes` gets (name, whether it went in).
fn restore_apps(j: &mut Value, apps: &Value, locking: bool, bx: &LockedBox, notes: &mut Vec<(String, bool)>) {
    for sv in j.get_mut("servers").and_then(Value::as_array_mut).into_iter().flatten() {
        let (id, name) = (js::string_or_empty(sv.get("id")), js::string_or_empty(sv.get("name")));
        let name = if name.is_empty() { id.clone() } else { name };
        for (k, v) in sv.get_mut("env").and_then(Value::as_object_mut).into_iter().flatten() {
            let from_key = apps.get(&id).and_then(|a| a.get(k)).and_then(Value::as_str);
            let plain = from_key.or_else(|| v.as_str().filter(|s| !s.starts_with(crate::secret_box::PREFIX))).unwrap_or("").to_string();
            if plain.is_empty() {
                *v = json!("");
                continue;
            }
            let kept = if !locking { Some(plain) } else { bx.seal(&plain).filter(|_| bx.ready()) };
            notes.push((format!("{name}: {k}"), kept.is_some()));
            *v = json!(kept.unwrap_or_default());
        }
    }
}

/// stageRestore: the parts asked for are unpacked into inn/restore-waiting (they go in at the next start), the keys
/// this computer doesn't have are put back when the passcode opens them, and the door settings go in config.json
/// switched off. What happened, for the card.
pub fn stage(b: &Brain, file: &str, want: &Want, now: f64) -> Result<Value, String> {
    let cfg = b.cfg();
    owner_only(&cfg)?;
    let info = read(file)?;
    let zip_file = PathBuf::from(js::string_or_empty(info.get("file")));
    let (entries, _) = zip::read_list(&zip_file)?;
    let has: Vec<String> = info["parts"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(str::to_string)).collect();
    let parts: Vec<String> = has.into_iter().filter(|p| want.parts.contains(p)).collect();
    // A wrong passcode stops everything here, before anything changes.
    let opened = match want.keys.as_ref().filter(|_| info["keys"] == true) {
        Some(pass) => Some(open_keys(&entry(&zip_file, &entries, SECRETS).ok_or("The locked keys in that backup are damaged.")?, pass)?),
        None => None,
    };
    if parts.is_empty() && opened.is_none() {
        return Err("Choose at least one thing to restore.".into());
    }
    let bx = b.locked_box();
    let locking = crate::mesh::lock_secrets(&cfg);
    let mut notes: Vec<(String, bool)> = Vec::new();
    let mut files = 0;
    if !parts.is_empty() {
        let inn = dir_of(&cfg, "innDir");
        let (waiting, tmp) = (inn.join("restore-waiting"), inn.join("restore-waiting.new"));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&inn).map_err(|e| e.to_string())?;
        let mut pairs: Vec<(String, String)> = Vec::new();
        for k in ["innDir", "agentDir"] {
            let (from, to) = (js::string_or_empty(info["from"].get(k)), js::string_or_empty(get(&cfg, k)));
            if !from.is_empty() && !to.is_empty() && from != to {
                pairs.push((from, to));
            }
        }
        let apps = opened.as_ref().map(|o| o["mcpEnv"].clone()).unwrap_or(json!({}));
        let r = (|| -> Result<(), String> {
            zip::unzip(&zip_file, &tmp)?;
            let root = tmp.join("inn");
            for p in all_files(&root) {
                let rel = rel_of(&root, &p);
                if !parts.iter().any(|x| x == part_of(&rel)) {
                    std::fs::remove_file(&p).map_err(|e| e.to_string())?;
                    continue;
                }
                files += 1;
                if !rel.ends_with(".json") || std::fs::metadata(&p).map_or(0, |m| m.len()) > 50_000_000 {
                    continue;
                }
                // A chat locked with a passcode isn't JSON here: it goes in as it is.
                let Some(mut j) = js::read_json_strict(&p) else { continue };
                rebase_json(&mut j, &pairs);
                match rel.as_str() {
                    "bob/settings.json" => safe_settings(&mut j),
                    "bob/mcp-servers.json" => restore_apps(&mut j, &apps, locking, &bx, &mut notes),
                    "bob/schedules.json" => schedules_off(&mut j),
                    _ => {}
                }
                std::fs::write(&p, crate::saving::spaced(&j, if rel == "bob/settings.json" { 2 } else { 1 })).map_err(|e| e.to_string())?;
            }
            for e in std::fs::read_dir(&tmp).map_err(|e| e.to_string())?.flatten() {
                if e.file_name() != "inn" {
                    let _ = if e.path().is_dir() { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
                }
            }
            let from = zip_file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let plan = json!({ "at": js::iso_time(now), "from": from, "made": info["made"], "parts": parts, "files": files });
            std::fs::write(tmp.join("plan.json"), crate::saving::spaced(&plan, 2)).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_dir_all(&waiting);
            std::fs::rename(&tmp, &waiting).map_err(|e| e.to_string())
        })();
        if let Err(e) = r {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
    }
    // Keys: only the ones this computer doesn't have yet.
    let (mut restored, mut kept, mut failed) = (Vec::new(), Vec::new(), Vec::new());
    let data = dir_of(&cfg, "dataDir");
    for (name, value) in opened.as_ref().and_then(|o| o["keys"].as_object()).into_iter().flatten().filter(|(k, _)| key_name_ok(k)) {
        if !crate::rooms::rent_key(&cfg, &b.machine, &bx, name).is_empty() || crate::secret_box::has_key(&data, name) {
            kept.push(name.clone());
        } else if b.save_key(name, &js::string(Some(value))).is_ok() {
            restored.push(name.clone());
        } else {
            failed.push(name.clone());
        }
    }
    let mut doors = false;
    let phone = opened.as_ref().map(|o| js::string_or_empty(o.get("phonePasscode"))).unwrap_or_default();
    let want_doors = parts.iter().any(|p| p == "settings") && info["doors"] == true;
    let config = dir_of(&cfg, "configFile");
    // An unreadable config.json is left alone.
    if let Some(raw) = js::read_json_strict(&config).filter(|r| r.is_object() && (want_doors || !phone.is_empty())) {
        let mut next = raw.clone();
        if want_doors {
            let d = entry(&zip_file, &entries, DOORS).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
            for (k, v) in doors_of(&d) {
                let mut cur = next.get(&k).and_then(Value::as_object).cloned().unwrap_or_default();
                cur.extend(v.as_object().cloned().unwrap_or_default());
                next[&k] = Value::Object(cur);
                doors = true;
            }
        }
        let mut phone_in = false;
        if !phone.is_empty() && !truthy(raw.pointer("/remote/passcode")) {
            let mut r = next.get("remote").and_then(Value::as_object).cloned().unwrap_or_default();
            r.insert("passcode".into(), json!(js::slice(&phone, 64)));
            r.insert("enabled".into(), json!(false));
            match crate::mesh::with_key(&next, "remote", &Value::Object(r), locking, &bx) {
                Ok(v) => {
                    next = v;
                    phone_in = true;
                }
                Err(_) => failed.push("phone passcode".into()),
            }
        }
        if next != raw {
            if crate::saving::save_json(&config, &next, 2).is_err() {
                doors = false;
                if phone_in {
                    failed.push("phone passcode".into());
                }
            } else if phone_in {
                restored.push("phone passcode".into());
            }
        }
    }
    for (name, ok) in notes {
        if ok { &mut restored } else { &mut failed }.push(name);
    }
    Ok(json!({ "ok": true, "waiting": files > 0, "files": files, "parts": parts, "made": info["made"], "brains": info["brains"], "keys": { "restored": restored, "kept": kept, "failed": failed }, "doors": doors }))
}

/// Every file under a folder (links left out).
fn all_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut kids: Vec<_> = std::fs::read_dir(dir).map(|r| r.flatten().collect()).unwrap_or_default();
    kids.sort_by_key(|e| e.file_name());
    for e in kids {
        match e.file_type() {
            Ok(t) if t.is_dir() => out.extend(all_files(&e.path())),
            Ok(t) if t.is_file() => out.push(e.path()),
            _ => {}
        }
    }
    out
}

fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    if std::fs::rename(from, to).is_err() {
        std::fs::copy(from, to)?;
        std::fs::remove_file(from)?;
    }
    Ok(())
}

/// applyWaitingRestore: the waiting files go into place. bob-core calls it as it starts, before any setting is read.
/// What they replace is moved to inn/archive/before restore <date>, never deleted. None when nothing waits.
pub fn apply_waiting(b: &Brain, now: f64) -> Option<Value> {
    let inn = &b.home.inn_dir;
    let waiting = inn.join("restore-waiting");
    if !waiting.join("plan.json").is_file() {
        return None;
    }
    let plan = js::read_json(&waiting.join("plan.json")).unwrap_or(json!({}));
    let keep = inn.join("archive").join(format!("before restore {}", stamp(&b.machine, now)));
    let src = waiting.join("inn");
    let (mut placed, mut kept, mut failed) = (0, 0, Vec::new());
    for p in all_files(&src) {
        let rel = p.strip_prefix(&src).unwrap_or(&p);
        let target = inn.join(rel);
        let r = (|| -> std::io::Result<()> {
            if target.exists() {
                move_file(&target, &keep.join(rel))?;
                kept += 1;
            }
            move_file(&p, &target)
        })();
        match r {
            Ok(()) => placed += 1,
            Err(e) => {
                // The old file goes back rather than leaving nothing in its place.
                if !target.exists() && keep.join(rel).exists() {
                    let _ = move_file(&keep.join(rel), &target);
                }
                failed.push(format!("{}: {e}", rel_of(&src, &p)));
            }
        }
    }
    // What couldn't go in is kept, out of the way, rather than thrown away.
    if failed.is_empty() {
        let _ = std::fs::remove_dir_all(&waiting);
    } else {
        let _ = std::fs::remove_file(waiting.join("plan.json"));
    }
    failed.truncate(20);
    let s = |k: &str| js::string_or_empty(plan.get(k));
    let out = json!({ "at": js::iso_time(now), "from": s("from"), "made": s("made"), "parts": plan.get("parts").cloned().unwrap_or(json!([])), "placed": placed, "kept": kept, "keptIn": if kept > 0 { js::ps(&keep) } else { String::new() }, "failed": failed });
    let _ = crate::saving::save_json(&b.home.data_dir.join("restore-result.json"), &out, 2);
    crate::logbook::log(&b.cfg(), "settings", &format!("a restore went in at the start: {placed} files{}", if failed.is_empty() { String::new() } else { format!(", {} couldn't go in", failed.len()) }));
    Some(out)
}

// ---------------------------------------------------------------- the automatic backup

fn state_file(cfg: &Value) -> PathBuf {
    dir_of(cfg, "dataDir").join("backup-state.json")
}

fn state(cfg: &Value) -> Map<String, Value> {
    let mut st = js::spread(Some(&json!({ "lastAuto": 0, "lastFile": "", "lastError": "" })));
    st.extend(js::spread(js::read_json_strict(&state_file(cfg)).as_ref()));
    st
}

/// BackupKeeper.tick: a backup when one is due (each day or week), or now with `force`; the newest few are kept.
/// Held while a person other than the owner is in. A failed one is tried again a period later.
pub fn tick(b: &Brain, force: bool, now: f64) -> Option<Value> {
    let cfg = b.cfg();
    if truthy(cfg.get("profileNow")) {
        return None;
    }
    let s = crate::config::clean_backup(get(&cfg, "backup"));
    let mut st = state(&cfg);
    if !force {
        let gap = if s["every"] == "day" { 864e5 } else { 7.0 * 864e5 };
        let last = Some(js::number(st.get("lastAuto"))).filter(|t| t.is_finite()).unwrap_or(0.0);
        if s["auto"] != true || s["folder"] == "" || now - last < gap - 600e3 {
            return None;
        }
    }
    let folder = js::string_or_empty(s.get("folder"));
    let r = make(b, &folder, &Want { parts: all_parts(), keys: None, auto: true }, now);
    st.insert("lastAuto".into(), js::num(now.floor()));
    match &r {
        Ok(r) => {
            let gone = prune_auto(Path::new(&folder), js::number(s.get("keep")) as usize);
            st.insert("lastFile".into(), r["file"].clone());
            st.insert("lastError".into(), json!(""));
            let name = Path::new(r["file"].as_str().unwrap_or("")).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            crate::logbook::log(&cfg, "settings", &format!("automatic backup saved: {name} ({} files){}", r["files"], if gone > 0 { format!(", {gone} older removed") } else { String::new() }));
        }
        Err(e) => {
            st.insert("lastError".into(), json!(e));
            crate::logbook::log(&cfg, "settings", &format!("automatic backup not saved: {e}"));
        }
    }
    let _ = crate::saving::save_json(&state_file(&cfg), &Value::Object(st), 2);
    r.ok()
}

/// Two minutes after start, then once an hour, until the brain stops.
pub fn start_timer(b: &Brain) {
    let (twin, loops) = (b.twin(), b.loops.clone());
    b.loops.spawn("backups", move || {
        let mut wait = 120;
        while loops.sleep(std::time::Duration::from_secs(wait)) {
            tick(&twin, false, js::now_ms());
            wait = 3600;
        }
    });
}

// ---------------------------------------------------------------- the routes

/// Whether the window can close and open again for a restore: bob-core was started by it.
fn can_restart(b: &Brain) -> bool {
    b.machine.env("BOB_APP_DIR").is_some()
}

/// GET /api/backup: what Settings shows under Back up and move. Only on this computer itself.
pub fn get_backup(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, FAR);
    }
    let cfg = b.cfg();
    let mut state = Value::Object(state(&cfg));
    js::normalize(&mut state); // keys that are numbers go first, as in a JavaScript object
    Reply::ok(json!({
        "settings": crate::config::clean_backup(get(&cfg, "backup")),
        "state": state,
        "lastRestore": js::read_json_strict(&dir_of(&cfg, "dataDir").join("restore-result.json")).unwrap_or(Value::Null),
        "canRestart": can_restart(b),
        "waiting": js::exists(&dir_of(&cfg, "innDir").join("restore-waiting").join("plan.json")),
        "parts": PARTS.iter().map(|p| json!({ "id": p.id, "label": p.label, "what": p.what })).collect::<Vec<_>>(),
        "keysHere": keys_here(&cfg, &b.machine, &b.locked_box()),
        "minPasscode": MIN_PASSCODE
    }))
}

const FAR: &str = "Backups are made and restored on this computer itself.";

/// POST /api/backup { backup }: the automatic backup's settings.
pub fn post_backup(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, FAR);
    }
    let cfg = b.cfg();
    let failed = |e: &str| Reply::ok(json!({ "ok": false, "error": e }));
    if let Err(e) = owner_only(&cfg) {
        return failed(&e);
    }
    let mut merged = js::spread(cfg.get("backup").filter(|v| truthy(Some(v))));
    merged.extend(js::spread(c.body.as_ref().and_then(|x| x.get("backup")).filter(|v| truthy(Some(v)))));
    let next = crate::config::clean_backup(Some(&Value::Object(merged)));
    let folder = js::string_or_empty(next.get("folder"));
    if !folder.is_empty() && crate::computer_routes::is_inside_dir(&js::string_or_empty(cfg.get("innDir")), &folder) {
        return Reply::err(400, INSIDE);
    }
    if next["auto"] == true && folder.is_empty() {
        return Reply::err(400, "Pick a folder for the automatic backups first.");
    }
    let mut s = crate::config::Settings::open(&b.home, &b.machine);
    if let Err(e) = s.save(&json!({ "backup": next })) {
        return failed(&e.to_string());
    }
    let said = if next["auto"] == true { format!("on, every {}, keeps {}", js::string(next.get("every")), js::string(next.get("keep"))) } else { "off".into() };
    crate::logbook::log(&s.cfg, "settings", &format!("automatic backup: {said} (your click)"));
    get_backup(b, c)
}

/// The zip to restore, picked in the window; "" when cancelled.
fn pick_zip(b: &Brain) -> Result<String, String> {
    let ask = json!({ "do": "pick", "folder": false, "title": "Pick a backup to restore", "filters": [{ "name": "Backups", "extensions": ["zip"] }] });
    match b.outside.window_ask(&ask, std::time::Duration::from_secs(600)) {
        Some(v) => Ok(js::string_or_empty(Some(&v))),
        None => Err("No window answered to pick a file. Send the backup's path as file instead.".into()),
    }
}

/// POST /api/backup/browse, /save, /now, /pick, /restore, /restart. A refusal is { ok: false, error }, as Bob's.
pub fn post_other(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, FAR);
    }
    let Some(what) = c.path.strip_prefix("/api/backup/").filter(|w| ["browse", "save", "now", "pick", "restore", "restart"].contains(w)) else { return Reply::err(404, "not found") };
    let body = c.body.clone().unwrap_or(json!({}));
    let r = owner_only(&b.cfg()).and_then(|_| act(b, c, what, &body, js::now_ms()));
    Reply::ok(r.unwrap_or_else(|e| json!({ "ok": false, "error": e })))
}

fn act(b: &Brain, c: &Call, what: &str, body: &Value, now: f64) -> Result<Value, String> {
    let log = |t: &str| crate::logbook::log(&b.cfg(), "settings", t);
    let picked = |k: &str| js::string_or_empty(body.get(k).filter(|v| v.is_string()));
    let want = || Want {
        parts: match body.get("parts") {
            Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
            _ => all_parts(),
        },
        keys: (body.get("keys") == Some(&Value::Bool(true))).then(|| picked("passcode")),
        auto: false,
    };
    let cancelled = || Ok(json!({ "ok": false, "cancelled": true }));
    match what {
        "browse" => Ok(json!({ "folder": crate::window_routes::pick_folder(b, "backup")? })),
        "now" => {
            let r = tick(b, true, now);
            let mut v = json!({ "ok": r.is_some(), "file": r.map(|r| r["file"].clone()).unwrap_or(json!("")) });
            for (k, x) in get_backup(b, c).body.as_object().cloned().unwrap_or_default() {
                v[k] = x;
            }
            Ok(v)
        }
        "save" => {
            let folder = match picked("folder") {
                f if !f.is_empty() => f,
                _ => crate::window_routes::pick_folder(b, "backup")?,
            };
            if folder.is_empty() {
                return cancelled();
            }
            let mut r = make(b, &folder, &want(), now)?;
            let file = js::string_or_empty(r.get("file"));
            let name = Path::new(&file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let keys = if r["keys"] == 0 { String::new() } else { format!(", {} keys locked with a passcode", r["keys"]) };
            log(&format!("backup saved: {name} ({} files{keys}, your click)", r["files"]));
            r["ok"] = json!(true);
            r["shown"] = json!(crate::shell::open::reveal(b, &file));
            Ok(r)
        }
        "pick" => {
            let file = match picked("file") {
                f if !f.is_empty() => f,
                _ => pick_zip(b)?,
            };
            if file.is_empty() {
                return cancelled();
            }
            let mut r = read(&file)?;
            r["ok"] = json!(true);
            Ok(r)
        }
        "restore" => {
            let mut r = stage(b, &picked("file"), &want(), now)?;
            let keys = r["keys"]["restored"].as_array().map_or(0, Vec::len);
            log(&format!("restore picked: {} files wait for the next start{}{} (your click)", r["files"], if keys > 0 { format!(", {keys} keys put back") } else { String::new() }, if r["doors"] == true { ", Discord and Telegram details back (switched off)" } else { "" }));
            r["canRestart"] = json!(can_restart(b));
            Ok(r)
        }
        _ => {
            if !can_restart(b) || !b.outside.window(&json!({ "do": "restart" })) {
                return Err("Close Lightsmith and open it again: the restore goes in as it starts.".into());
            }
            log("restarting for the restore (your click)");
            Ok(json!({ "ok": true }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(name: &str) -> (PathBuf, Brain) {
        let dir = std::env::temp_dir().join(format!("ls-backup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home/inn/bob/sessions")).unwrap();
        std::fs::create_dir_all(dir.join("out")).unwrap();
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        let home = crate::home::Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(dir.join("config.json").to_string_lossy().into()),
            "BOB_AGENT_DIR" => Some(dir.join("home").to_string_lossy().into()),
            _ => None,
        })
        .unwrap();
        (dir, Brain::with_machine(home, crate::Machine::test()))
    }

    fn put(dir: &Path, rel: &str, text: &str) {
        let f = dir.join("home/inn").join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }

    fn got(dir: &Path, rel: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join("home/inn").join(rel)).unwrap()).unwrap()
    }

    const T: f64 = 1_772_445_600_000.0;

    fn say(b: &Brain, path: &str, body: Value) -> Value {
        post_other(b, &Call::post(path, body)).body
    }

    /// One home backed up with its keys and restored into another, new one.
    #[test]
    fn a_backup_goes_into_a_new_home() {
        let (a, ba) = home("from");
        let own = js::ps(&a.join("home/inn"));
        put(&a, "bob/sessions/2026-01-01-0900.json", r#"{"id":"2026-01-01-0900","title":"Moved","messages":[]}"#);
        put(&a, "bob/settings.json", &json!({ "userName": "Pat", "hands": { "on": true }, "autostart": true, "saveDir": format!("{own}{MAIN_SEPARATOR}pictures"), "rentals": { "enabled": { "x": true }, "current": "x" }, "backup": { "auto": true, "folder": "/b", "every": "day", "keep": 3 } }).to_string());
        put(&a, "bob/schedules.json", r#"{"list":[{"id":"1","name":"Daily","enabled":true}]}"#);
        put(&a, "bob/mcp-servers.json", r#"{"servers":[{"id":"fs","name":"Files","env":{"TOKEN":"app-secret-value"}}]}"#);
        put(&a, "bob-memory.md", "- likes tea\n");
        put(&a, "bob/spending.json", "[]");
        put(&a, "bob/keys.json", r#"{"GROQ_API_KEY":"groq-secret-value"}"#);
        put(&a, "tools/_scratch/x.txt", "no");
        put(&a, "tools/tidy/tool.mjs", "export default 1");
        std::fs::write(a.join("config.json"), r#"{"telegram":{"enabled":true,"token":"tg-secret-value","chat":"7"},"remote":{"enabled":true,"passcode":"phone-secret"}}"#).unwrap();

        let out = js::ps(&a.join("out"));
        assert_eq!(say(&ba, "/api/backup/save", json!({ "folder": own }))["error"], INSIDE);
        assert_eq!(say(&ba, "/api/backup/save", json!({ "folder": out, "parts": [] }))["error"], "Choose at least one thing to back up.");
        assert!(say(&ba, "/api/backup/save", json!({ "folder": out, "keys": true, "passcode": "short" }))["error"].as_str().unwrap().contains("at least 8"));
        let r = say(&ba, "/api/backup/save", json!({ "folder": out, "keys": true, "passcode": "a long passcode" }));
        assert_eq!((r["ok"].as_bool(), r["keys"].as_i64()), (Some(true), Some(3)), "{r}");
        let file = r["file"].as_str().unwrap().to_string();
        // No secret is readable anywhere in the zip, packed or not.
        let (entries, _) = zip::read_list(Path::new(&file)).unwrap();
        for e in entries.iter().filter(|e| !e.dir) {
            let text = String::from_utf8_lossy(&zip::read_entry(Path::new(&file), e).unwrap()).into_owned();
            assert!(!text.contains("secret"), "{} holds a secret", e.name);
            assert!(!e.name.contains("spending") && !e.name.contains("_scratch") && !e.name.ends_with("bob/keys.json"), "{}", e.name);
        }

        let (c, bc) = home("to");
        bc.box_cache.put(&c.join("home/inn/bob"), LockedBox::with_key([7; 32], "test"));
        put(&c, "bob-memory.md", "- an older note\n");
        let info = say(&bc, "/api/backup/pick", json!({ "file": file }));
        assert_eq!((info["ok"].as_bool(), info["keys"].as_bool(), info["counts"]["chats"].as_i64()), (Some(true), Some(true), Some(1)), "{info}");
        let wrong = say(&bc, "/api/backup/restore", json!({ "file": file, "keys": true, "passcode": "not that one" }));
        assert_eq!(wrong["error"], "That passcode doesn't open the keys in this backup.");
        assert!(!c.join("home/inn/restore-waiting").exists(), "a wrong passcode changes nothing");
        let r = say(&bc, "/api/backup/restore", json!({ "file": file, "keys": true, "passcode": "a long passcode" }));
        assert_eq!((r["ok"].as_bool(), r["waiting"].as_bool(), r["doors"].as_bool()), (Some(true), Some(true), Some(true)), "{r}");
        assert_eq!(r["keys"], json!({ "restored": ["GROQ_API_KEY", "phone passcode", "Files: TOKEN"], "kept": [], "failed": [] }));
        assert_eq!(std::fs::read_to_string(c.join("home/inn/bob-memory.md")).unwrap(), "- an older note\n", "nothing in use is touched yet");

        let done = apply_waiting(&bc, T).unwrap();
        assert_eq!((done["kept"].as_i64(), &done["failed"]), (Some(1), &json!([])), "{done}");
        assert!(apply_waiting(&bc, T).is_none());
        assert_eq!(std::fs::read_to_string(c.join("home/inn/bob-memory.md")).unwrap(), "- likes tea\n");
        assert_eq!(std::fs::read_to_string(Path::new(done["keptIn"].as_str().unwrap()).join("bob-memory.md")).unwrap(), "- an older note\n");
        assert_eq!(got(&c, "bob/sessions/2026-01-01-0900.json")["title"], "Moved");
        let s = got(&c, "bob/settings.json");
        assert_eq!((s["userName"].as_str(), s.get("hands"), s.get("autostart"), &s["rentals"], s["backup"]["auto"].as_bool()), (Some("Pat"), None, None, &json!({ "enabled": {}, "current": "" }), Some(false)));
        assert_eq!(s["saveDir"], js::ps(&c.join("home").join("inn").join("pictures")), "paths follow the home");
        assert_eq!(got(&c, "bob/schedules.json")["list"][0]["enabled"], false);
        let cfg: Value = serde_json::from_str(&std::fs::read_to_string(c.join("config.json")).unwrap()).unwrap();
        let bx = bc.locked_box();
        assert_eq!(bx.open(cfg["remote"]["passcode"].as_str().unwrap()), "phone-secret");
        assert_eq!(bx.open(got(&c, "bob/mcp-servers.json")["servers"][0]["env"]["TOKEN"].as_str().unwrap()), "app-secret-value");
        assert_eq!(crate::secret_box::saved_key(&c.join("home/inn/bob"), &bx, "GROQ_API_KEY"), "groq-secret-value");
        assert_eq!((&cfg["telegram"], cfg["remote"]["enabled"].as_bool()), (&json!({ "enabled": false, "chat": "7" }), Some(false)));
        let _ = (std::fs::remove_dir_all(&a), std::fs::remove_dir_all(&c));
    }

    #[test]
    fn only_the_parts_ticked_come_back() {
        let (a, b) = home("parts");
        put(&a, "bob/sessions/2026-01-01-0900.json", r#"{"id":"2026-01-01-0900"}"#);
        put(&a, "quick-notes.md", "milk");
        let r = make(&b, &js::ps(&a.join("out")), &Want { parts: all_parts(), ..Default::default() }, T).unwrap();
        let r = stage(&b, r["file"].as_str().unwrap(), &Want { parts: vec!["notes".into()], ..Default::default() }, T).unwrap();
        assert_eq!((r["files"].as_i64(), &r["parts"]), (Some(1), &json!(["notes"])));
        assert!(!a.join("home/inn/restore-waiting/inn/bob").join("sessions/2026-01-01-0900.json").exists());
        let _ = std::fs::remove_dir_all(&a);
    }

    #[test]
    fn automatic_backups_run_when_due_and_only_their_own_oldest_go() {
        let (a, b) = home("auto");
        let out = a.join("out");
        put(&a, "quick-notes.md", "milk");
        std::fs::write(out.join("Lightsmith backup 2020-01-01 0900.zip"), "made by hand").unwrap();
        std::fs::write(out.join("holiday (automatic).zip"), "someone's own").unwrap();
        let set = post_backup(&b, &Call::post("/api/backup", json!({ "backup": { "auto": true, "folder": js::ps(&out), "every": "day", "keep": 2 } })));
        assert_eq!(set.body["settings"]["auto"], true, "{:?}", set.body);
        let first = tick(&b, false, T).unwrap();
        assert!(first["file"].as_str().unwrap().ends_with("Lightsmith backup 2026-03-02 1000 (automatic).zip"), "{first}");
        assert!(tick(&b, false, T + 3600e3).is_none(), "not due yet");
        for d in 1..=3 {
            assert!(tick(&b, false, T + d as f64 * 864e5).is_some());
        }
        let mut names: Vec<String> = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names.len(), 4, "{names:?}");
        assert!(names.contains(&"holiday (automatic).zip".to_string()) && names.contains(&"Lightsmith backup 2020-01-01 0900.zip".to_string()));
        let r = read(&js::ps(&out.join(names.iter().rfind(|n| is_auto_name(n)).unwrap()))).unwrap();
        assert_eq!((r["auto"].as_bool(), r["keys"].as_bool()), (Some(true), Some(false)));
        let _ = std::fs::remove_dir_all(&a);
    }

    #[test]
    fn other_files_are_refused_in_plain_words() {
        let (a, b) = home("refused");
        let f = a.join("out/x.zip");
        std::fs::write(&f, "not a zip").unwrap();
        assert!(read(&js::ps(&f)).is_err());
        assert_eq!(read("").unwrap_err(), "That file can't be found.");
        let mut far = Call::post("/api/backup/save", json!({}));
        far.local = false;
        assert_eq!(post_other(&b, &far).status, 403);
        assert!(say(&b, "/api/backup/restart", json!({}))["error"].as_str().unwrap().starts_with("Close Lightsmith"));
        let _ = std::fs::remove_dir_all(&a);
    }

    #[test]
    fn saved_paths_move_with_the_home() {
        let win = [("C:\\Bob\\inn".to_string(), "/home/x/inn".to_string())];
        assert_eq!(rebase("c:/bob/INN\\made\\a.png", &win, '/').as_deref(), Some("/home/x/inn/made/a.png"));
        assert_eq!(rebase("C:\\Bob\\inner", &win, '/'), None);
        assert_eq!(rebase("I live in C:\\Bob\\inn", &win, '/'), None);
        let unix = [("/home/a/inn".to_string(), "D:\\Light\\inn".to_string())];
        assert_eq!(rebase("/home/a/inn/x/y", &unix, '\\').as_deref(), Some("D:\\Light\\inn\\x\\y"));
        assert_eq!(rebase("/home/a/INN/x", &unix, '\\'), None);
    }
}
