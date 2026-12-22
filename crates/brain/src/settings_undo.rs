// "Settings undo (last 20)" (src/settings-undo.js), off unless turned on. While it's on, every change to Bob's settings
// is kept in inn/bob/settings-undo.json: when, which settings, what they were and what they became. Node hooks it to
// config.js's saveSettings and replaceSettings (watchSettings); here config::Settings calls `record` the same way.
// "Put it back" (POST /api/settings-undo, group "settings-writes") sets those settings to what they were.

use crate::config::{tables, Settings};
use crate::js::{self, get, is_true};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::ops::Not;
use std::path::{Path, PathBuf};

pub const UNDO_MAX: usize = 20;
/// Kept by Bob himself, not changed by a person in Settings.
const BOOKKEEPING: &[&str] = &["catalogAddedGot", "saveDirsUsed", "wantsAsked", "setupDone", "sessionBy", "string", "activeModels", "catalogAdded"];

pub fn undo_on(cfg: &Value) -> bool {
    is_true(get(cfg, "settingsUndo"))
}

pub fn undo_file(cfg: &Value) -> PathBuf {
    Path::new(&js::string(get(cfg, "dataDir"))).join("settings-undo.json")
}

fn read(cfg: &Value) -> Vec<Value> {
    match js::read_json(&undo_file(cfg)) {
        Some(Value::Array(a)) => a,
        _ => Vec::new(),
    }
}

fn write(cfg: &Value, list: &[Value]) {
    let f = undo_file(cfg);
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = PathBuf::from(format!("{}.tmp", f.to_string_lossy()));
    if std::fs::write(&tmp, crate::saving::spaced(&Value::Array(list.to_vec()), 1)).is_ok() {
        let _ = std::fs::rename(&tmp, &f);
    }
}

/// Math.random().toString(36).slice(2, 10): eight letters and digits.
fn new_id() -> String {
    const ABC: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    crate::agent::live::random_bytes(8).iter().map(|b| ABC[(*b as usize) % 36] as char).collect()
}

/// JSON.stringify(a) === JSON.stringify(b): key order counts, as it does in Node.
fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    a.map(crate::saving::compact) == b.map(crate::saving::compact)
}

/// The keys a change touched, each as it was or is (None: not set), in the change's order (config.js snap).
pub type Snap = Vec<(String, Option<Value>)>;

fn at_key<'a>(m: &'a Snap, k: &str) -> Option<&'a Value> {
    m.iter().find(|(x, _)| x == k).and_then(|(_, v)| v.as_ref())
}

/// settings-undo.js record: one change, `before` and `after` holding the same keys (cfg as it was and as it is now).
/// `cfg` is the settings after the change: undo is asked of them, as Node asks it.
pub fn record(cfg: &Value, before: &Snap, after: &Snap, now: f64) -> Option<Value> {
    if !undo_on(cfg) {
        return None;
    }
    let keys: Vec<&String> = after.iter().map(|(k, _)| k).filter(|k| !BOOKKEEPING.contains(&k.as_str()) && same(at_key(before, k), at_key(after, k)).not()).collect();
    if keys.is_empty() {
        return None;
    }
    let val = |m: &Snap, k: &str| at_key(m, k).cloned().unwrap_or(Value::Null);
    let mut changes = Map::new();
    for k in &keys {
        changes.insert((*k).clone(), json!({ "before": val(before, k), "after": val(after, k) }));
    }
    let entry = json!({ "id": new_id(), "at": js::num(now), "keys": changes });
    let mut list = read(cfg);
    // Typing in a box saves on each change: the same settings changed again within a minute fold into one line.
    let fold = list.last().is_some_and(|last| {
        let at = last.get("at").and_then(Value::as_f64).unwrap_or(f64::NAN);
        let last_keys: Vec<&String> = last.get("keys").and_then(Value::as_object).map(|o| o.keys().collect()).unwrap_or_default();
        now - at < 60_000.0 && last_keys == keys
    });
    if fold {
        let last = list.last_mut().unwrap();
        for k in &keys {
            last["keys"][k.as_str()]["after"] = entry["keys"][k.as_str()]["after"].clone();
        }
        last["at"] = js::num(now);
        if keys.iter().all(|k| same(Some(&last["keys"][k.as_str()]["before"]), Some(&last["keys"][k.as_str()]["after"]))) {
            list.pop();
        }
    } else {
        list.push(entry.clone());
    }
    let from = list.len().saturating_sub(UNDO_MAX);
    write(cfg, &list[from..]);
    Some(entry)
}

/// settings-undo.js labelFor: the name Settings shows for a setting.
fn label_for(k: &str) -> String {
    tables()["undoLabels"].get(k).and_then(Value::as_str).unwrap_or(k).to_string()
}

/// settings-undo.js short: a value as the list shows it.
fn short(v: &Value) -> String {
    let s = match v {
        Value::Null => return "(not set)".into(),
        Value::Bool(true) => return "on".into(),
        Value::Bool(false) => return "off".into(),
        Value::String(s) => s.clone(),
        v => crate::saving::compact(v),
    };
    if js::len16(&s) > 60 {
        format!("{}...", js::slice(&s, 57))
    } else {
        s
    }
}

/// settings-undo.js undoView: newest first.
pub fn undo_view(cfg: &Value) -> Value {
    let list: Vec<Value> = read(cfg)
        .iter()
        .rev()
        .map(|e| {
            let changes: Vec<Value> = e.get("keys").and_then(Value::as_object).map(|o| o.iter().map(|(k, v)| json!({ "key": k, "label": label_for(k), "was": short(&v["before"]), "now": short(&v["after"]) })).collect()).unwrap_or_default();
            json!({ "id": e.get("id").cloned().unwrap_or(Value::Null), "at": e.get("at").cloned().unwrap_or(Value::Null), "changes": changes })
        })
        .collect();
    json!({ "on": undo_on(cfg), "list": list })
}

/// settings-undo.js putBack: those settings go back to what they were (replaceSettings, not recorded); the line leaves
/// the list.
fn put_back(s: &mut Settings, id: &str) -> Value {
    let mut list = read(&s.cfg);
    let Some(i) = list.iter().position(|x| x.get("id").and_then(Value::as_str) == Some(id)) else {
        return json!({ "ok": false, "why": "That change isn't on the list any more." });
    };
    let e = list[i].clone();
    let keys = e.get("keys").and_then(Value::as_object).cloned().unwrap_or_default();
    let patch: Map<String, Value> = keys.iter().filter(|(_, v)| !v["before"].is_null()).map(|(k, v)| (k.clone(), v["before"].clone())).collect();
    if !patch.is_empty() {
        s.quiet = true;
        let r = s.replace(&Value::Object(patch));
        s.quiet = false;
        if let Err(e) = r {
            // Node's replaceSettings throws out of the route: the server's own 500.
            return json!({ "error": e.to_string() });
        }
    }
    list.remove(i);
    write(&s.cfg, &list);
    json!({ "ok": true, "keys": keys.keys().map(|k| label_for(k)).collect::<Vec<_>>() })
}

/// POST /api/settings-undo { id }: Put it back (harness-routes.js), only on this computer.
pub fn post(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Only on this replicant matrix itself.");
    }
    let id = c.body.as_ref().and_then(|v| v.get("id")).filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
    let mut s = Settings::open(&b.home, &b.machine);
    let mut r = put_back(&mut s, &id);
    if r.get("error").is_some() {
        return Reply::err(500, r["error"].as_str().unwrap_or(""));
    }
    let ok = is_true(get(&r, "ok"));
    if ok {
        let keys: Vec<String> = r["keys"].as_array().map(|a| a.iter().map(|k| js::string(Some(k))).collect()).unwrap_or_default();
        crate::logbook::log(&s.cfg, "settings", &format!("put back: {} (your click)", keys.join(", ")));
    }
    r["undo"] = undo_view(&s.cfg);
    Reply { status: if ok { 200 } else { 404 }, ..Reply::ok(r) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(v: Value) -> Snap {
        v.as_object().unwrap().iter().map(|(k, x)| (k.clone(), if x.is_null() { None } else { Some(x.clone()) })).collect()
    }

    #[test]
    fn records_folds_and_drops_a_change_undone_within_the_minute() {
        let dir = std::env::temp_dir().join(format!("ls-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = json!({ "settingsUndo": true, "dataDir": dir.to_string_lossy() });
        assert!(record(&json!({ "dataDir": "x" }), &snap(json!({ "tray": true })), &snap(json!({ "tray": false })), 1e12).is_none());
        assert!(record(&cfg, &snap(json!({ "setupDone": false })), &snap(json!({ "setupDone": true })), 1e12).is_none());
        record(&cfg, &snap(json!({ "tray": true })), &snap(json!({ "tray": false })), 1e12).unwrap();
        assert_eq!(read(&cfg).len(), 1);
        record(&cfg, &snap(json!({ "tray": false })), &snap(json!({ "tray": true })), 1e12 + 1000.0);
        assert!(read(&cfg).is_empty(), "changed back within a minute: the line goes");
        record(&cfg, &snap(json!({ "catName": null })), &snap(json!({ "catName": "Rex" })), 1e12);
        let list = read(&cfg);
        assert_eq!(list[0]["keys"]["catName"], json!({ "before": null, "after": "Rex" }));
        assert_eq!(list[0]["id"].as_str().unwrap().len(), 8);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn put_back_sets_the_old_values_without_a_new_line() {
        let dir = std::env::temp_dir().join(format!("ls-undo-back-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home").join("inn").join("bob")).unwrap();
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        let home = crate::home::Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(dir.join("config.json").to_string_lossy().into()),
            "BOB_AGENT_DIR" => Some(dir.join("home").to_string_lossy().into()),
            _ => None,
        })
        .unwrap();
        let m = crate::config::Machine::test();
        let mut s = Settings::open(&home, &m);
        s.save(&json!({ "settingsUndo": true, "catName": "Tom" })).unwrap();
        s.save(&json!({ "tray": true })).unwrap();
        let list = read(&s.cfg);
        assert_eq!(list.len(), 2, "turning it on is the first line: {list:?}");
        let id = list[1]["id"].as_str().unwrap().to_string();
        assert_eq!(put_back(&mut s, "gone")["ok"], json!(false));
        let r = put_back(&mut s, &id);
        assert_eq!(r, json!({ "ok": true, "keys": ["Minimise to tray"] }));
        assert_eq!(read(&s.cfg).len(), 1);
        // tray had no value before: nothing to set back, as Node skips a null "before".
        assert_eq!(s.cfg["tray"], json!(true));
        let v = undo_view(&s.cfg);
        let labels: Vec<&Value> = v["list"][0]["changes"].as_array().unwrap().iter().map(|c| &c["label"]).collect();
        assert_eq!(labels, [&json!("Bob's cat"), &json!("Settings undo (last 20)")], "in the order clean() gives the keys");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
