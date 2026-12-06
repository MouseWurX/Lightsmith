// The app's own reads: GET /api/update/status (update.js updateStatus) and POST /api/activity (server.js: the window
// says the person is using Bob).

use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::Path;

/// The last `n` lines of a file that aren't blank (update.js tail), or ''.
fn tail(f: &Path, n: usize) -> String {
    let Ok(t) = std::fs::read(f) else { return String::new() };
    let t = String::from_utf8_lossy(&t);
    let lines: Vec<&str> = t.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).filter(|l| !js::trim(l).is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// updateStatus at `now`: the update's last state as Bob wrote it. "starting" for more than 8 seconds says the update
/// window never took over, with the last line the launch logged. Node also writes that back into the status file; Rust
/// only reads.
pub fn update_status(cfg: &Value, m: &crate::Machine, now: f64) -> Value {
    let data = Path::new(&js::string_or_empty(get(cfg, "dataDir"))).to_path_buf();
    let Some(mut st) = js::read_json_strict(&data.join("update-status.json")) else { return json!({}) };
    if st.get("id").and_then(Value::as_str) == Some("starting") && !truthy(st.get("error")) {
        // Date.parse(st.startedAt || 0): no start time reads as "0", which Date.parse takes for the year 2000.
        let started = if truthy(st.get("startedAt")) { crate::everyday::date_parse(m, &js::string(st.get("startedAt"))) } else { 946_684_800_000.0 - (m.local_offset)(946_684_800_000) as f64 * 60_000.0 };
        if now - started > 8000.0 {
            let last = tail(&data.join("update-launch-log.txt"), 1);
            let words = format!("The update window didn't start within 8 seconds. Windows started: {}", if last.is_empty() { "(nothing logged)" } else { &last });
            if let Some(o) = st.as_object_mut() {
                o.insert("error".into(), json!(words));
            }
        }
    }
    if truthy(Some(&st)) {
        st
    } else {
        json!({})
    }
}

/// GET /api/update/status.
pub fn get_update_status(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(update_status(&b.cfg(), &b.machine, js::now_ms()))
}

/// POST /api/activity: the window says the person is using Bob, so an update never restarts him meanwhile. Cut-over:
/// the time of the last activity is Node's memory (brain.lastActivity); Rust answers as Node does, and bob-core's
/// `Brain::activity` (called for every POST) touches the chat desk's idle clock when the desk runs.
pub fn post_activity(_b: &Brain, _c: &Call) -> Reply {
    Reply::ok(json!({ "ok": true }))
}

// ---------------------------------------------------------------- Back up and move (backup.js backupView)

/// backup.js gatherKeys and keyCountOf: how many keys and passcodes this computer has for a backup. Keys by name (Bob's
/// own list, the names his settings use and every key saved in Settings), read as rentKeyEnv reads them and then from
/// the locked box; the phone passcode; and the values in each connected app's environment (mcp-servers.json).
pub fn keys_here(cfg: &Value, m: &crate::Machine, bx: &crate::secret_box::LockedBox) -> usize {
    let data = Path::new(&js::string_or_empty(get(cfg, "dataDir"))).to_path_buf();
    let name_re = |k: &str| crate::secret_box::key_name_ok(k);
    let id_re = |v: Option<&Value>| v.and_then(Value::as_str).filter(|s| (1..=12).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())).map(str::to_uppercase);
    let mut names: Vec<String> = crate::voice::tables()["backup"]["keyNames"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
    let rentals = get(cfg, "rentals").and_then(|r| r.get("list")).filter(|v| truthy(Some(v))).cloned();
    for r in js::concat_list(rentals.as_ref()) {
        if let Some(k) = r.get("keyEnv").and_then(Value::as_str).filter(|k| name_re(k)) {
            names.push(k.into());
        }
    }
    for c in js::concat_list(get(cfg, "cloud")) {
        if let Some(k) = c.get("apiKeyEnv").and_then(Value::as_str).filter(|k| name_re(k)) {
            names.push(k.into());
        }
    }
    let mt = get(cfg, "moreTools");
    for c in js::concat_list(mt.and_then(|x| x.get("calendars")).filter(|v| truthy(Some(v)))) {
        if let Some(id) = id_re(c.get("id")) {
            names.push(format!("BOB_CALENDAR_{id}"));
        }
    }
    for a in js::concat_list(mt.and_then(|x| x.get("apis")).filter(|v| truthy(Some(v)))) {
        if let Some(id) = id_re(a.get("id")) {
            names.push(format!("BOB_API_{id}"));
        }
    }
    names.extend(crate::secret_box::key_names(&data));
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    let mut n = 0;
    for k in &names {
        let mut v = js::trim(&crate::rooms::rent_key(cfg, m, bx, k)).to_string();
        if v.is_empty() {
            v = js::trim(&crate::secret_box::saved_key(&data, bx, k)).to_string();
        }
        if !v.is_empty() && js::len16(&v) <= 4096 && !v.contains(['\r', '\n', '\0']) {
            n += 1;
        }
    }
    // The phone passcode, as config.json holds it, opened (Lightsmith's own settings leave secrets out).
    let raw = js::read_json(Path::new(&js::string_or_empty(get(cfg, "configFile")))).unwrap_or(Value::Null);
    let phone = match raw.get("remote").filter(|r| truthy(Some(r))).and_then(|r| r.get("passcode")) {
        Some(Value::String(p)) if !p.is_empty() => bx.open(p),
        x => js::string_or_empty(x),
    };
    if js::len16(&phone) >= 6 && !phone.starts_with(crate::secret_box::PREFIX) {
        n += 1;
    }
    if let Some(Value::Array(servers)) = js::read_json(&data.join("mcp-servers.json")).as_ref().and_then(|j| j.get("servers")) {
        for sv in servers {
            let Some(env) = sv.get("env").filter(|e| sv.get("id").is_some_and(Value::is_string) && (e.is_object() || e.is_array())) else { continue };
            let opened = crate::secret_box::open_copy(env, bx, true);
            n += js::spread(Some(&opened)).values().filter(|v| v.as_str().is_some_and(|s| !s.is_empty())).count();
        }
    }
    n
}

/// GET /api/backup: what Settings shows under Back up and move. Only on this computer itself. Inside Bob's own window
/// Node can start Bob again for a restore (canRestart), which Rust can't tell, so there it answers 501.
pub fn get_backup(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Backups are made and restored on this replicant matrix itself.");
    }
    if b.machine.env("BOB_APP_DIR").is_some() {
        return Reply::err(501, "not ported yet: Back up and move inside Bob's window (whether it can start Bob again)");
    }
    let cfg = b.cfg();
    let data = Path::new(&js::string_or_empty(get(&cfg, "dataDir"))).to_path_buf();
    let inn = Path::new(&js::string_or_empty(get(&cfg, "innDir"))).to_path_buf();
    let mut state = serde_json::Map::new();
    state.insert("lastAuto".into(), json!(0));
    state.insert("lastFile".into(), json!(""));
    state.insert("lastError".into(), json!(""));
    if let Some(saved) = js::read_json_strict(&data.join("backup-state.json")) {
        for (k, v) in js::spread(Some(&saved)) {
            state.insert(k, v);
        }
    }
    let mut state = Value::Object(state);
    js::normalize(&mut state); // keys that are numbers go first, as in a JavaScript object
    let last_restore = js::read_json_strict(&data.join("restore-result.json")).unwrap_or(Value::Null);
    let t = &crate::voice::tables()["backup"];
    let keys = keys_here(&cfg, &b.machine, &b.locked_box());
    Reply::ok(json!({
        "settings": crate::config::clean_backup(get(&cfg, "backup")),
        "state": state,
        "lastRestore": last_restore,
        "canRestart": false,
        "waiting": js::exists(&inn.join("restore-waiting").join("plan.json")),
        "parts": t["parts"],
        "keysHere": keys,
        "minPasscode": t["minPasscode"]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stuck_start_says_what_windows_started() {
        let dir = std::env::temp_dir().join(format!("ls-app-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("update-status.json"), r#"{"id":"starting","startedAt":"2026-03-02T10:00:00.000Z"}"#).unwrap();
        std::fs::write(dir.join("update-launch-log.txt"), "first\r\nsecond line\r\n\r\n").unwrap();
        let cfg = json!({ "dataDir": dir.to_string_lossy() });
        let m = crate::Machine::test();
        let t = 1_772_445_600_000.0;
        assert!(update_status(&cfg, &m, t + 5000.0).get("error").is_none());
        assert_eq!(update_status(&cfg, &m, t + 9000.0)["error"], "The update window didn't start within 8 seconds. Windows started: second line");
        std::fs::write(dir.join("update-status.json"), "null").unwrap();
        assert_eq!(update_status(&cfg, &m, t), json!({}));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
