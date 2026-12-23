// Settings that live only in config.json (Bob's own install file), with no route in Node: GET and POST
// /api/core/config. Group "config", always on in bob-core (Node has no /api/core routes, so nothing is shadowed).
//
// Node reads config.json once, at start, and never writes it, so a change saved here takes effect the next time the
// brain starts; the answer says so (restart: true). settings.json still wins over config.json for gpuVramGB and
// maestro (mergeSettings), and the answer names any key it shadows. Unknown keys and their order are kept.

use crate::{home, Brain, Call, Reply};
use serde_json::{json, Map, Value};

/// The keys, flat: a dot means a key inside an object ("llamacpp.port" is config.llamacpp.port).
pub const KEYS: &[&str] = &["host", "port", "llamacpp.port", "gpuVramGB", "comfy", "maestro", "readRoots", "readOnlyRoots", "remote.bindAddress", "projects", "labChat", "fileSearch", "fileSearchFolders", "fileSearchSkip"];

fn get_path<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(v, |v, k| v.get(k))
}

fn set_path(v: &mut Value, key: &str, val: Value) {
    let mut cur = v;
    let parts: Vec<&str> = key.split('.').collect();
    for k in &parts[..parts.len() - 1] {
        if !cur.get(*k).is_some_and(Value::is_object) {
            cur.as_object_mut().unwrap().insert(k.to_string(), json!({}));
        }
        cur = cur.get_mut(*k).unwrap();
    }
    cur.as_object_mut().unwrap().insert(parts[parts.len() - 1].to_string(), val);
}

fn view(cfg: &Value, saved: &Value) -> Value {
    let mut m = Map::new();
    for k in KEYS {
        // Instant file search is on unless switched off, so an unset key reads as on.
        let unset = if *k == crate::file_index::KEY_ON { Value::Bool(true) } else { Value::Null };
        m.insert(k.to_string(), get_path(cfg, k).cloned().unwrap_or(unset));
    }
    let shadowed: Vec<&str> = ["gpuVramGB", "maestro"].into_iter().filter(|k| saved.get(*k).is_some()).collect();
    json!({ "config": m, "shadowed": shadowed, "file": "config.json", "appliesAt": "next start" })
}

fn port_ok(v: &Value) -> bool {
    v.as_u64().is_some_and(|p| (1024..=65535).contains(&p))
}

fn text_ok(v: &Value, max: usize) -> bool {
    v.as_str().is_some_and(|s| !s.trim().is_empty() && s.len() <= max && !s.chars().any(char::is_control))
}

/// Checks one value; Err says why, in the app's voice.
pub fn check(key: &str, v: &Value) -> Result<Value, String> {
    let bad = |why: &str| Err(format!("{key}: {why}"));
    match key {
        "host" | "remote.bindAddress" => {
            if text_ok(v, 255) && !v.as_str().unwrap().contains(' ') {
                Ok(json!(v.as_str().unwrap().trim()))
            } else {
                bad("must be an address such as 127.0.0.1")
            }
        }
        "port" | "llamacpp.port" => if port_ok(v) { Ok(v.clone()) } else { bad("must be a port number from 1024 to 65535") },
        "gpuVramGB" => match v {
            Value::Null => Ok(Value::Null),
            Value::Number(n) if n.as_f64().is_some_and(|x| (0.0..=1024.0).contains(&x)) => Ok(v.clone()),
            _ => bad("must be empty or a number of GB from 0 to 1024"),
        },
        "maestro" => match v {
            Value::Null | Value::Object(_) => Ok(v.clone()),
            _ => bad("must be empty or an object"),
        },
        "comfy" => {
            let Some(o) = v.as_object() else { return bad("must be an object") };
            for (k, x) in o {
                let ok = match k.as_str() {
                    "url" => x.as_str().is_some_and(|s| s.starts_with("http://") || s.starts_with("https://")),
                    "workflowFile" | "promptNodeId" => x.is_string(),
                    "timeoutSeconds" => x.as_u64().is_some_and(|t| (1..=86400).contains(&t)),
                    _ => true,
                };
                if !ok {
                    return bad(&format!("{k} has the wrong kind of value"));
                }
            }
            Ok(v.clone())
        }
        // Lab tools in chat (agent/lab_tools.rs): Lightsmith's own, read fresh at every chat turn, so it applies at once.
        "labChat" => match v {
            Value::Bool(_) | Value::Null => Ok(v.clone()),
            _ => bad("must be true or false"),
        },
        // Instant file search (file_index.rs): Lightsmith's own, read fresh on every call, so it applies at once.
        "fileSearch" => match v {
            Value::Bool(_) | Value::Null => Ok(v.clone()),
            _ => bad("must be true or false"),
        },
        "readRoots" | "readOnlyRoots" | "fileSearchFolders" | "fileSearchSkip" => match v.as_array() {
            Some(a) if a.len() <= 200 && a.iter().all(|x| text_ok(x, 4096)) => Ok(v.clone()),
            _ => bad("must be a list of folders"),
        },
        "projects" => match v.as_object() {
            Some(o) if o.len() <= 500 && o.iter().all(|(k, p)| !k.trim().is_empty() && text_ok(p, 4096)) => Ok(v.clone()),
            _ => bad("must map each project name to its folder"),
        },
        _ => bad("is not a config.json setting this route changes"),
    }
}

pub fn get(brain: &Brain, _: &Call) -> Reply {
    let cfg = home::read_json(&brain.home.config_file).unwrap_or_else(|| json!({}));
    let saved = home::read_json(&brain.home.settings_file()).unwrap_or_else(|| json!({}));
    Reply::ok(view(&cfg, &saved))
}

/// { "<key>": value, ... }: all or nothing. A comfy object is merged into the one there.
pub fn post(brain: &Brain, call: &Call) -> Reply {
    let Some(Value::Object(patch)) = &call.body else { return Reply::err(400, "Send the settings to change as a JSON object.") };
    let Some(mut cfg) = home::read_json(&brain.home.config_file).filter(Value::is_object) else {
        return Reply::err(500, "config.json can't be read, so nothing was changed.");
    };
    for (k, v) in patch {
        let v = match check(k, v) {
            Ok(v) => v,
            Err(e) => return Reply::err(400, &e),
        };
        let v = match (k.as_str(), get_path(&cfg, k)) {
            ("comfy", Some(Value::Object(old))) => {
                let mut m = old.clone();
                m.extend(v.as_object().unwrap().clone());
                Value::Object(m)
            }
            _ => v,
        };
        set_path(&mut cfg, k, v);
    }
    let (p, lp) = (get_path(&cfg, "port").and_then(Value::as_u64), get_path(&cfg, "llamacpp.port").and_then(Value::as_u64));
    if p.is_some() && p == lp {
        return Reply::err(400, "port and llamacpp.port must be different.");
    }
    if let Err(e) = write_atomic(&brain.home.config_file, &cfg) {
        return Reply::err(500, &format!("config.json couldn't be saved ({e}); nothing was changed."));
    }
    let saved = home::read_json(&brain.home.settings_file()).unwrap_or_else(|| json!({}));
    let mut out = view(&cfg, &saved);
    out["restart"] = json!(true);
    Reply::ok(out)
}

/// Write beside, then rename over: a crash never leaves half a file. Two-space JSON, as Bob's installer writes it.
fn write_atomic(path: &std::path::Path, v: &Value) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(v)? + "\n")?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Home;

    fn brain(tag: &str, cfg: Value) -> (Brain, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("ls-core-config-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
        std::fs::write(root.join("config.json"), cfg.to_string()).unwrap();
        let home = Home::new(root.join("config.json"), Some(root.join("home")), &cfg);
        (Brain::with_machine(home, crate::config::Machine::test()), root)
    }

    #[test]
    fn reads_and_saves_the_config_only_keys_keeping_the_rest() {
        let (b, root) = brain("save", json!({ "zeta": 1, "port": 7777, "llamacpp": { "port": 8091, "ctx": 32768 }, "comfy": { "url": "http://127.0.0.1:8188", "timeoutSeconds": 300 } }));
        let r = get(&b, &Call::get("/api/core/config"));
        assert_eq!(r.body["config"]["llamacpp.port"], 8091);
        assert_eq!(r.body["config"]["host"], Value::Null);
        let r = post(&b, &Call::post("/api/core/config", json!({ "llamacpp.port": 8092, "comfy": { "timeoutSeconds": 600 }, "remote.bindAddress": "100.64.0.1", "projects": { "site": "/work/site" } })));
        assert_eq!(r.status, 200, "{:?}", r.body);
        assert_eq!(r.body["restart"], true);
        let saved = home::read_json(&root.join("config.json")).unwrap();
        assert_eq!(saved["llamacpp"], json!({ "port": 8092, "ctx": 32768 }));
        assert_eq!(saved["comfy"], json!({ "url": "http://127.0.0.1:8188", "timeoutSeconds": 600 }));
        assert_eq!(saved["remote"]["bindAddress"], "100.64.0.1");
        assert_eq!(saved.as_object().unwrap().keys().next().unwrap(), "zeta", "order kept");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_bad_value_changes_nothing() {
        let (b, root) = brain("bad", json!({ "port": 7777, "llamacpp": { "port": 8091 } }));
        for patch in [json!({ "port": 80 }), json!({ "port": 8091 }), json!({ "readRoots": "C:/" }), json!({ "gpuVramGB": "16" }), json!({ "comfy": { "url": "ftp://x" } }), json!({ "nope": 1 }), json!({ "host": "a b" })] {
            let r = post(&b, &Call::post("/api/core/config", patch.clone()));
            assert_eq!(r.status, 400, "{patch}");
        }
        assert_eq!(home::read_json(&root.join("config.json")).unwrap(), json!({ "port": 7777, "llamacpp": { "port": 8091 } }));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn settings_json_shadowing_is_reported() {
        let (b, root) = brain("shadow", json!({ "gpuVramGB": 16 }));
        std::fs::write(root.join("home/inn/bob/settings.json"), r#"{"gpuVramGB": 12}"#).unwrap();
        assert_eq!(get(&b, &Call::get("/api/core/config")).body["shadowed"], json!(["gpuVramGB"]));
        let _ = std::fs::remove_dir_all(root);
    }
}
