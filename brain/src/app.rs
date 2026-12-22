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

/// backup.js keyNames: every key name a backup looks for (Bob's own list, the names the settings use and every key saved
/// in Settings), each once.
pub(crate) fn key_names_here(cfg: &Value) -> Vec<String> {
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
    names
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
