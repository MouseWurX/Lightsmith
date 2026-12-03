// The safety pages' reads: GET /api/lock/state and /api/lock (lock.js lockView), /api/quarantine (quarantine.js
// quarantineView), /api/no-internet (no-internet-routes.js noInternetView), /api/private-web (private-web-routes.js
// privateWebView) and /api/trace-log (trace-log-routes.js traceLogView). The fixed lists come from Bob's source through
// brain/tools/rest-tables.mjs.
//
// Rust answers only while no passcode lock is on (Brain::may_answer), so the lock reads give Node's answer for a lock
// that is off.

use crate::js::{self, get, is_true};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn tables() -> &'static Value {
    &crate::voice::tables()["safety"]
}

fn not_here(msg: &str) -> Reply {
    Reply::err(403, msg)
}

/// lock.js lockOn: switched on and a passcode set.
pub fn lock_on(cfg: &Value) -> bool {
    let l = get(cfg, "lock");
    is_true(l.and_then(|l| get(l, "enabled"))) && js::truthy(l.and_then(|l| get(l, "wrapped")))
}

/// lock.js idleMinutes: Math.round(Number(...)), more than 0, at most a day.
fn idle_minutes(cfg: &Value) -> Value {
    let n = js::round(js::number(js::at(cfg, &["lock", "idleMinutes"])));
    if n.is_finite() && n > 0.0 {
        js::num(n.min(js::number(Some(&tables()["lockMaxIdle"]))))
    } else {
        json!(0)
    }
}

/// vault.js vaultOn. cfg.profileNow (a person's profile open) is Node's memory, and Rust answers only without
/// profiles, so it is the owner's lock that counts.
fn vault_on(cfg: &Value) -> bool {
    is_true(js::at(cfg, &["lock", "encrypt"])) && is_true(js::at(cfg, &["lock", "enabled"]))
}

/// GET /api/lock/state. Node answers it before its door; with the lock on, Rust never answers (Node's lock page does).
pub fn get_lock_state(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    Reply::ok(json!({ "enabled": c.local && lock_on(&cfg), "locked": false }))
}

/// GET /api/lock: lockView(cfg, winLock). open (the vault key held after the passcode is typed) and here (how many
/// windows hold a token) are Node's memory; with the lock off they are false and 0.
pub fn get_lock(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("The passcode lock can only be changed on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    Reply::ok(json!({
        "enabled": lock_on(&cfg),
        "passcodeSet": js::truthy(js::at(&cfg, &["lock", "wrapped"])),
        "idleMinutes": idle_minutes(&cfg),
        "encrypt": vault_on(&cfg),
        "open": false,
        "minLength": tables()["lockMinLen"],
        "here": 0,
    }))
}

// ---------------------------------------------------------------- clan.js copyName, read only

fn clan() -> &'static Value {
    &crate::voice::tables()["clan"]
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

/// What `c.name.toLowerCase()` gives, or the TypeError Node stops on.
fn lower_name(c: &Value) -> Result<String, String> {
    match c.get("name") {
        Some(Value::String(s)) => Ok(s.to_lowercase()),
        None => Err("Cannot read properties of undefined (reading 'toLowerCase')".into()),
        Some(Value::Null) => Err("Cannot read properties of null (reading 'toLowerCase')".into()),
        Some(_) => Err("c.name.toLowerCase is not a function".into()),
    }
}

/// clan.js copyName: the name the copy with this key goes by. Node gives a new name the first time and writes it to
/// the clan roll (inn/bob/clan.json); this works out the same name and writes nothing, so it gives the same name again
/// on the next call. Err is the TypeError Node answers 500 with for a roll it can't read the names of.
/// Ok(None) is a roll entry with no name (undefined in Node).
pub fn copy_name(data_dir: &Path, key: &str) -> Result<Option<Value>, String> {
    Ok(copy_names(data_dir, &[key])?.remove(0))
}

/// copyName called for each key in turn, as Node does when one answer asks for several copies' names (Adventure's
/// players): a name given to one key is on the roll when the next is named. Nothing is written.
pub fn copy_names(data_dir: &Path, keys: &[&str]) -> Result<Vec<Option<Value>>, String> {
    // readRoll: JSON.parse, or { copies: [] } when the file can't be read or parsed.
    let roll = js::read_json_strict(&data_dir.join("clan.json")).unwrap_or_else(|| json!({ "copies": [] }));
    let mut copies = match &roll {
        Value::Null => return Err("Cannot read properties of null (reading 'copies')".into()),
        Value::Object(o) => match o.get("copies") {
            Some(Value::Array(a)) => a.clone(),
            None => return Err("Cannot read properties of undefined (reading 'find')".into()),
            Some(Value::Null) => return Err("Cannot read properties of null (reading 'find')".into()),
            Some(_) => return Err("roll.copies.find is not a function".into()),
        },
        // A number, text or list read as the roll: its .copies is undefined.
        _ => return Err("Cannot read properties of undefined (reading 'find')".into()),
    };
    keys.iter().map(|k| name_on_roll(&mut copies, k)).collect()
}

/// One copyName on a roll held in memory: the name, with the roll changed as Node changes it (a retired entry's key
/// moved aside, the new name added).
fn name_on_roll(copies: &mut Vec<Value>, key: &str) -> Result<Option<Value>, String> {
    let t = clan();
    let model_names: Vec<String> = strs(&t["modelNames"]);
    let is_model_name = |n: &Value| {
        let s = if js::truthy(Some(n)) { js::string(Some(n)) } else { String::new() }.to_lowercase();
        model_names.iter().any(|m| m.to_lowercase() == s)
    };
    let mut have = None;
    for (i, c) in copies.iter().enumerate() {
        if c.is_null() {
            return Err("Cannot read properties of null (reading 'key')".into());
        }
        if c.get("key").and_then(Value::as_str) == Some(key) {
            have = Some(i);
            break;
        }
    }
    if let Some(i) = have {
        let name = copies[i].get("name").cloned();
        let retired = name.as_ref().is_some_and(|n| t["retired"].get(key).and_then(Value::as_array).is_some_and(|r| r.contains(n)));
        if !retired && !is_model_name(name.as_ref().unwrap_or(&Value::Null)) {
            return Ok(name);
        }
        if let Some(o) = copies[i].as_object_mut() {
            o.insert("key".into(), Value::String(format!("{key}:retired")));
        }
    }
    let mut used = std::collections::HashSet::new();
    for c in copies.iter() {
        used.insert(lower_name(c)?);
    }
    for f in t["founders"].as_object().into_iter().flat_map(|o| o.values()) {
        used.insert(js::string_or_empty(f.get("name")).to_lowercase());
    }
    for list in t["retired"].as_object().into_iter().flat_map(|o| o.values()) {
        for n in strs(list) {
            used.insert(n.to_lowercase());
        }
    }
    for n in &model_names {
        used.insert(n.to_lowercase());
    }
    let job = if key.starts_with("cloud:") { "cloud" } else { key.split(':').next().unwrap_or("") };
    let free = |list: Vec<String>| list.into_iter().find(|n| !used.contains(&n.to_lowercase()));
    let founder = t["founders"].get(key).and_then(|f| f.get("name")).and_then(Value::as_str);
    let mut name = match founder {
        Some(f) if !copies.iter().any(|c| c.get("name").and_then(Value::as_str) == Some(f)) => Some(f.to_string()),
        _ => free(strs(&t["pool"]))
            .or_else(|| free(strs(&t["byJob"][job])))
            .or_else(|| free(strs(&t["general"])))
            .or_else(|| free(t["byJob"].as_object().into_iter().flat_map(|o| o.values()).flat_map(strs).collect())),
    };
    let mut n = copies.len() + 2;
    while name.is_none() {
        if !used.contains(&format!("bob-{n}")) {
            name = Some(format!("Bob-{n}"));
        }
        n += 1;
    }
    copies.push(json!({ "key": key, "name": name }));
    Ok(name.map(Value::String))
}

// ---------------------------------------------------------------- Quarantine (quarantine.js)

/// quarantine.js loadState: who is in quarantine now and the last 20.
fn quarantine_state(data_dir: &Path) -> (Value, Vec<Value>) {
    match js::read_json_strict(&data_dir.join("quarantine.json")) {
        Some(Value::Null) | None => (Value::Null, vec![]),
        Some(s) => {
            let active = s.get("active").filter(|a| js::truthy(Some(a)) && js::truthy(a.get("who"))).cloned().unwrap_or(Value::Null);
            let history = s.get("history").and_then(Value::as_array).cloned().unwrap_or_default();
            let from = history.len().saturating_sub(20);
            (active, history[from..].to_vec())
        }
    }
}

/// GET /api/quarantine: quarantineView. Node's reviewerName also writes a new reviewer name to the clan roll the first
/// time; Rust works out the same name and writes nothing.
pub fn get_quarantine(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let data_dir = PathBuf::from(js::string_or_empty(get(&cfg, "dataDir")));
    let (active, history) = quarantine_state(&data_dir);
    let from = history.len().saturating_sub(5);
    let last: Vec<Value> = history[from..].iter().rev().cloned().collect();
    let reviewer = match copy_name(&data_dir, "reviewer") {
        Ok(n) => n,
        Err(e) => return Reply::err(500, &e),
    };
    let on = is_true(js::at(&cfg, &["quarantine", "on"]));
    let mut out = Map::new();
    out.insert("on".into(), json!(on));
    out.insert("logbook".into(), json!(js::string_or_empty(get(&cfg, "logbook"))));
    out.insert("active".into(), active);
    out.insert("history".into(), Value::Array(last));
    // undefined (a roll entry with no name) is left out of Node's JSON.
    if let Some(r) = reviewer {
        out.insert("reviewer".into(), r);
    }
    out.insert("triggers".into(), tables()["quarantineTriggers"].clone());
    Reply::ok(Value::Object(out))
}

// ---------------------------------------------------------------- No internet and Private web

/// GET /api/no-internet: noInternetView, the switch, its ticks and the allowed sites, with what stops and what keeps.
pub fn get_no_internet(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("No internet is set on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    let mut v = crate::config::no_internet_of(get(&cfg, "noInternet")).as_object().cloned().unwrap_or_default();
    v.insert("stops".into(), tables()["noInternetStops"].clone());
    v.insert("keeps".into(), tables()["noInternetKeeps"].clone());
    Reply::ok(Value::Object(v))
}

/// GET /api/private-web: privateWebView. desktop (Bob's window can route a fetch) and browser (Bob's browser window)
/// are the desktop app's own (Electron, Node's memory); Rust gives what Node gives without a window.
pub fn get_private_web(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("Private web is set on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    let mut v = crate::config::clean_private_web(get(&cfg, "privateWeb")).as_object().cloned().unwrap_or_default();
    let route = v.get("route").and_then(Value::as_str).unwrap_or("").to_string();
    let kind = if route.len() >= 5 && route[..5].eq_ignore_ascii_case("socks") {
        "socks"
    } else if route.is_empty() {
        ""
    } else {
        "http"
    };
    v.insert("kind".into(), json!(kind));
    v.insert("desktop".into(), json!(false));
    v.insert("browser".into(), json!(false));
    Reply::ok(Value::Object(v))
}

// ---------------------------------------------------------------- Monitoring log (trace-log.js)

/// The file names in a folder that pass `ok`, sorted, as full paths (readdirSync, or none).
fn files_in(dir: &Path, ok: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut names: Vec<String> = std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).filter_map(|e| e.file_name().into_string().ok()).filter(|n| ok(n)).collect()).unwrap_or_default();
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    names.into_iter().map(|n| dir.join(n)).collect()
}

/// `\d{8}-\d{6}(-\d+)?` and then ".txt", after a prefix.
fn stamped(name: &str, prefix: &str) -> bool {
    let Some(rest) = name.strip_prefix(prefix).and_then(|r| r.strip_suffix(".txt")) else { return false };
    let b = rest.as_bytes();
    if b.len() < 15 || !b[..8].iter().all(u8::is_ascii_digit) || b[8] != b'-' || !b[9..15].iter().all(u8::is_ascii_digit) {
        return false;
    }
    let tail = &rest[15..];
    tail.is_empty() || tail.strip_prefix('-').is_some_and(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()))
}

fn bytes_of(list: &[PathBuf]) -> u64 {
    list.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum()
}

/// trace-log.js logFiles: how many log files there are and how much they hold, the kept ones apart.
pub fn log_files(cfg: &Value) -> Value {
    let base = [get(cfg, "dataDir"), get(cfg, "innDir")].into_iter().find(|v| js::truthy(*v)).map(|v| js::string(v)).unwrap_or_else(|| ".".into());
    let dir = Path::new(&base).join("monitoring-log");
    let live = dir.join("bob-monitoring.txt");
    let mut files = files_in(&dir, |n| stamped(n, "bob-monitoring-"));
    if live.exists() {
        files.push(live);
    }
    let kept = files_in(&dir.join("kept"), |n| n == "kept-turns.txt" || stamped(n, "bob-monitoring-kept-"));
    json!({ "files": files.len(), "bytes": bytes_of(&files), "keptFiles": kept.len(), "keptBytes": bytes_of(&kept) })
}

/// trace-log.js logTail: the end of the live log file (its last 256 KB, from the first turn that starts in them), or ""
/// when there is none.
pub fn log_tail(cfg: &Value, max_bytes: u64) -> String {
    let base = [get(cfg, "dataDir"), get(cfg, "innDir")].into_iter().find(|v| js::truthy(*v)).map(|v| js::string(v)).unwrap_or_else(|| ".".into());
    let live = Path::new(&base).join("monitoring-log").join("bob-monitoring.txt");
    let Ok(st) = std::fs::metadata(&live) else { return String::new() };
    if st.len() <= max_bytes {
        return std::fs::read(&live).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    }
    let mut buf = vec![0u8; max_bytes as usize];
    let read = std::fs::File::open(&live).and_then(|mut f| {
        use std::io::{Read, Seek, SeekFrom};
        f.seek(SeekFrom::Start(st.len() - max_bytes))?;
        f.read_exact(&mut buf)
    });
    if read.is_err() {
        return String::new();
    }
    let t = String::from_utf8_lossy(&buf).into_owned();
    let t = match t.find("\n=== ") {
        Some(at) => t[at + 1..].to_string(),
        None => t,
    };
    format!("(showing the last {} KB; the whole file is bob-monitoring.txt in the monitoring-log folder)\n\n{t}", js::num_text(js::round(max_bytes as f64 / 1024.0)))
}

/// GET /api/trace-log/text: the end of the live log as plain text (the "Show the log" button opens it in a tab).
pub fn get_trace_log_text(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("The monitoring log is on this replicant matrix itself.");
    }
    let t = log_tail(&b.cfg(), 256 * 1024);
    let t = if t.is_empty() { "The monitoring log is empty. Turn it on in Settings, then ask me something.".to_string() } else { t };
    Reply::bytes(200, "text/plain; charset=utf-8", t.into_bytes())
}

/// GET /api/trace-log: traceLogView. recent (the last turns for the timeline) is Node's memory; Rust gives Node's
/// answer before any turn was logged.
pub fn get_trace_log(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here("The monitoring log is on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    let t = get(&cfg, "traceLog");
    let mb = js::number(t.and_then(|t| get(t, "maxMB")));
    let sizes = tables()["traceSizes"].as_array().cloned().unwrap_or_default();
    let max = if sizes.iter().any(|s| s["mb"].as_f64() == Some(mb)) { js::num(mb) } else { json!(1024) };
    let mut out = Map::new();
    out.insert("on".into(), json!(is_true(t.and_then(|t| get(t, "on")))));
    out.insert("maxMB".into(), max);
    out.insert("details".into(), json!(is_true(t.and_then(|t| get(t, "details")))));
    out.insert("gaming".into(), json!(get(&cfg, "session").and_then(Value::as_str) == Some("light")));
    out.insert("sizes".into(), Value::Array(sizes));
    for (k, v) in log_files(&cfg).as_object().into_iter().flatten() {
        out.insert(k.clone(), v.clone());
    }
    out.insert("recent".into(), json!([]));
    Reply::ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_log_shows_its_end_from_the_first_whole_turn() {
        let dir = std::env::temp_dir().join(format!("ls-log-tail-{}", std::process::id()));
        let logs = dir.join("monitoring-log");
        std::fs::create_dir_all(&logs).unwrap();
        let cfg = json!({ "dataDir": dir.to_string_lossy() });
        assert_eq!(log_tail(&cfg, 64), "");
        std::fs::write(logs.join("bob-monitoring.txt"), "=== one\nfirst turn here\n=== two\nsecond é\n").unwrap();
        assert_eq!(log_tail(&cfg, 1024), "=== one\nfirst turn here\n=== two\nsecond é\n");
        assert_eq!(log_tail(&cfg, 28), "(showing the last 0 KB; the whole file is bob-monitoring.txt in the monitoring-log folder)\n\n=== two\nsecond é\n");
        // Cut inside a turn with no turn after: the whole end, a letter cut in half shown as Node shows it.
        assert_eq!(log_tail(&cfg, 2), "(showing the last 0 KB; the whole file is bob-monitoring.txt in the monitoring-log folder)\n\n\u{fffd}\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stamped_log_names() {
        assert!(stamped("bob-monitoring-20261201-101010.txt", "bob-monitoring-"));
        assert!(stamped("bob-monitoring-20261201-101010-2.txt", "bob-monitoring-"));
        assert!(!stamped("bob-monitoring-20261201-101010-.txt", "bob-monitoring-"));
        assert!(!stamped("bob-monitoring-2026120-101010.txt", "bob-monitoring-"));
        assert!(!stamped("bob-monitoring.txt", "bob-monitoring-"));
    }

    #[test]
    fn a_new_reviewer_takes_the_first_free_name() {
        let dir = std::env::temp_dir().join(format!("ls-clan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(copy_name(&dir, "reviewer").unwrap(), Some(json!("Bobby Tables")));
        std::fs::write(dir.join("clan.json"), r#"{"copies":[{"key":"tinker","name":"Bobby Tables"},{"key":"reviewer","name":"Bub"}]}"#).unwrap();
        assert_eq!(copy_name(&dir, "reviewer").unwrap(), Some(json!("Bob++")));
        std::fs::write(dir.join("clan.json"), r#"{"copies":[{"key":"tinker","name":"Bobcat"}]}"#).unwrap();
        assert_eq!(copy_name(&dir, "tinker").unwrap(), Some(json!("Bobcat")));
        assert_eq!(copy_name(&dir, "painter").unwrap(), Some(json!("Bobcasso")));
        std::fs::write(dir.join("clan.json"), "{}").unwrap();
        assert!(copy_name(&dir, "reviewer").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
