// Small read routes of the "models" group that the Settings and chat pages ask for beside the brain list:
//   GET /api/presets   assistant presets and this chat's pick (presets.js presetsView)
//   GET /api/cloud     the cloud helpers and whether each one's key is here (cloud.js cloudStatus)
// Both read settings and files only, so they match Node while it runs.

use crate::js::{self, get, truthy};
use crate::{Brain, Call, Machine, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------- presets.js

const MAX_PRESETS: usize = 30;
const MAX_INSTRUCTIONS: usize = 4000;
const EFFORTS: &[&str] = &["low", "medium", "high", "extreme"];
const TOOL_GROUPS: &[(&str, &str)] = &[
    ("pictures", "Pictures, video, music and sound"),
    ("diagrams", "Diagrams"),
    ("documents", "Writing and searching files"),
    ("sandbox", "Sums in the sandbox"),
    ("memory", "Forgetting a topic"),
    ("howtos", "How-tos"),
    ("selfwork", "Working on a repository"),
    ("cloud", "Cloud helpers"),
    ("files", "Hands: files"),
    ("run", "Hands: run programs"),
    ("schedules", "Hands: schedules"),
    ("apps", "Hands: apps"),
    ("office", "Hands: office and converting"),
    ("security", "Hands: security and privacy"),
    ("maker", "Hands: his own tools"),
    ("browser", "Hands: his browser"),
    ("mcp", "Hands: connected apps"),
];

/// presets.js text(): no CR LF, no control characters but tab and line breaks, trimmed, cut to `max`.
fn text(v: Option<&Value>, max: usize) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    let s = s.replace("\r\n", "\n");
    let s: String = s.chars().filter(|c| !matches!(*c as u32, 0..=8 | 0x0b | 0x0c | 0x0e..=0x1f)).collect();
    js::slice(js::trim(&s), max)
}

/// newPresetId: 'p' and eight random hex digits (Node uses crypto; any fresh id will do, as Node's is random too).
fn new_preset_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    format!("p{:08x}", h.finish() as u32)
}

fn preset_id_ok(s: &str) -> bool {
    s.len() == 9 && s.starts_with('p') && s[1..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// cleanPreset.
pub fn clean_preset(p: &Value) -> Value {
    let id_in = js::string_or_empty(get(p, "id"));
    let id = if preset_id_ok(&id_in) { id_in } else { new_preset_id() };
    let name = Some(text(get(p, "name"), 40)).filter(|s| !s.is_empty()).unwrap_or_else(|| "My preset".into());
    let instructions = text(get(p, "instructions"), MAX_INSTRUCTIONS);
    let b = js::string_or_empty(get(p, "brain"));
    let brain_ok = js::chars_ok(&b, 1, 160, |c| js::word(c) || matches!(c, '.' | ':' | '/' | '@' | '+' | '-'));
    let brain = if brain_ok { b } else { String::new() };
    let effort = get(p, "effort").and_then(Value::as_str).filter(|e| EFFORTS.contains(e)).unwrap_or("");
    let t = get(p, "temperature");
    let temperature = match t {
        None | Some(Value::Null) => Value::Null,
        Some(Value::String(s)) if s.is_empty() => Value::Null,
        x => {
            let n = js::number(x);
            if n.is_finite() {
                js::num(js::round(n.clamp(0.0, 2.0) * 100.0) / 100.0)
            } else {
                Value::Null
            }
        }
    };
    let tools = match get(p, "tools") {
        Some(Value::String(s)) if s == "none" => json!("none"),
        Some(Value::Array(a)) => {
            let mut out: Vec<String> = Vec::new();
            for g in a.iter().map(|x| js::string(Some(x))) {
                if TOOL_GROUPS.iter().any(|(id, _)| *id == g) && !out.contains(&g) {
                    out.push(g);
                }
            }
            json!(out)
        }
        _ => json!("usual"),
    };
    json!({ "id": id, "name": name, "instructions": instructions, "brain": brain, "effort": effort, "temperature": temperature, "tools": tools })
}

/// cleanPresetList.
pub fn clean_preset_list(list: Option<&Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for p in js::concat_list(list).into_iter().take(MAX_PRESETS) {
        if !p.is_object() {
            continue;
        }
        let mut c = clean_preset(&p);
        if seen.iter().any(|s| c["id"] == *s) {
            c["id"] = json!(new_preset_id());
        }
        seen.push(js::string(get(&c, "id")));
        out.push(c);
    }
    out
}

pub(crate) fn safe_chat(id: &str) -> String {
    let s: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    s.chars().take(80).collect()
}

/// readPicks: inn/bob/chat-presets.json, { chatId: presetId }.
pub(crate) fn read_picks(cfg: &Value) -> Value {
    let f = Path::new(cfg["dataDir"].as_str().unwrap_or("")).join("chat-presets.json");
    match js::read_json_strict(&f) {
        Some(v @ Value::Object(_)) => v,
        _ => json!({}),
    }
}

/// presetBrains: the brains in Bob's slots.
fn preset_brains(cfg: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    if let Some(m) = cfg.get("models").and_then(Value::as_object) {
        for v in m.values() {
            if v.as_str().is_some_and(|s| !s.is_empty()) && !out.contains(v) {
                out.push(v.clone());
            }
        }
    }
    out
}

/// GET /api/presets?session=<chat>.
pub fn presets(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let list = clean_preset_list(cfg.get("presetList"));
    let chat = c.q("session").unwrap_or("");
    let picked = if chat.is_empty() {
        String::new()
    } else {
        let picks = read_picks(&cfg);
        js::string_or_empty(get(&picks, &safe_chat(chat)))
    };
    let picked = if list.iter().any(|p| p["id"] == *picked.as_str()) { picked } else { String::new() };
    Reply::ok(json!({
        "on": cfg.get("chatPresets") == Some(&json!(true)),
        "list": list,
        "picked": picked,
        "brains": preset_brains(&cfg),
        "groups": TOOL_GROUPS.iter().map(|(id, label)| json!({ "id": id, "label": label })).collect::<Vec<_>>(),
        "efforts": EFFORTS
    }))
}

// ---------------------------------------------------------------- cloud.js

pub(crate) struct Provider {
    id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) key: &'static str,
    page: &'static str,
    model: &'static str,
    models: &'static [&'static str],
    /// The service's fixed address (a settings file can't redirect the text), and whether it speaks Anthropic's
    /// Messages API (the rest speak OpenAI's chat completions).
    base: &'static str,
    anthropic: bool,
}

const PROVIDERS: &[Provider] = &[
    Provider { id: "anthropic", name: "Claude (Anthropic)", key: "ANTHROPIC_API_KEY", page: "https://console.anthropic.com/settings/keys", model: "claude-sonnet-5-5", models: &["claude-haiku-5-5", "claude-sonnet-5-5", "claude-opus-5-5"], base: "https://api.anthropic.com/v1", anthropic: true },
    Provider { id: "openai", name: "OpenAI", key: "OPENAI_API_KEY", page: "https://platform.openai.com/api-keys", model: "", models: &[], base: "https://api.openai.com/v1", anthropic: false },
    Provider { id: "gemini", name: "Gemini (Google)", key: "GEMINI_API_KEY", page: "https://aistudio.google.com/apikey", model: "", models: &[], base: "https://generativelanguage.googleapis.com/v1beta/openai", anthropic: false },
    Provider { id: "openrouter", name: "OpenRouter (many models)", key: "OPENROUTER_API_KEY", page: "https://openrouter.ai/keys", model: "", models: &[], base: "https://openrouter.ai/api/v1", anthropic: false },
];

/// A cloud helper's service by its id.
pub(crate) fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

fn key_name_ok(k: &str) -> bool {
    js::chars_ok(k, 3, 64, |c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Whether keys.json holds a key by this name (secret-box.js savedKey, without opening it: a locked one counts).
fn saved_key(cfg: &Value, k: &str) -> bool {
    let f: PathBuf = Path::new(cfg["dataDir"].as_str().unwrap_or("")).join("keys.json");
    js::read_json_strict(&f).is_some_and(|j| j.get(k).and_then(Value::as_str).is_some_and(|s| !s.is_empty()))
}

/// cloud.js keyEnv()[k] as a yes or no: the environment first, then the locked store (BOB_KEYS narrows it for test
/// Bobs). Windows also reads the user's saved environment from the registry; not ported (unproven in our lab, as we
/// have yet to test on Windows).
pub fn key_found(cfg: &Value, m: &Machine, k: &str) -> bool {
    let mode = m.env("BOB_KEYS").unwrap_or("");
    if mode == "store" {
        return key_name_ok(k) && saved_key(cfg, k);
    }
    if m.env(k).is_some_and(|v| !v.is_empty()) {
        return true;
    }
    if mode == "env" || !key_name_ok(k) {
        return false;
    }
    saved_key(cfg, k)
}

/// One cloud helper the assistant may hand a job to (cloud.js cloudHelpers): switched on, with a model and a key here.
#[derive(Debug, Clone, PartialEq)]
pub struct Helper {
    pub id: String,
    pub name: String,
    pub base: String,
    pub anthropic: bool,
    /// The name of the environment key that holds the service's key (never the key itself).
    pub key: String,
    pub model: String,
    pub max_tokens: Value,
}

/// cloud.js cloudHelpers: the built-in services switched on (Settings, Cloud helpers) with a model picked and a key
/// found, then the older config.json "cloud" entries. `has_key` says whether a key by that name is here
/// ([`key_found`]); nothing here reads a key's value.
pub fn cloud_helpers(cfg: &Value, has_key: &dyn Fn(&str) -> bool) -> Vec<Helper> {
    let on = cfg.get("cloudHelpers").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({}));
    let mut out = Vec::new();
    for p in PROVIDERS {
        let s = get(&on, p.id).cloned().unwrap_or(json!({}));
        let model = get(&s, "model").filter(|v| truthy(Some(v))).and_then(Value::as_str).unwrap_or(p.model).to_string();
        if get(&s, "enabled") == Some(&json!(true)) && !model.is_empty() && has_key(p.key) {
            let max_tokens = get(&s, "maxTokens").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!(4000));
            out.push(Helper { id: p.id.into(), name: p.name.into(), base: p.base.into(), anthropic: p.anthropic, key: p.key.into(), model, max_tokens });
        }
    }
    for c in cfg.get("cloud").and_then(Value::as_array).into_iter().flatten() {
        let text = |k: &str| c.get(k).map(|v| match v {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        });
        let key = text("apiKeyEnv").unwrap_or_default();
        let name = text("name").unwrap_or_else(|| "undefined".into());
        if truthy(c.get("enabled")) && truthy(c.get("apiKeyEnv")) && has_key(&key) && !out.iter().any(|o| o.name == name) {
            // { id: c.name, type: 'openai', maxTokens: 4000, ...c }: the entry's own fields win.
            out.push(Helper {
                id: text("id").unwrap_or_else(|| name.clone()),
                anthropic: c.get("type").and_then(Value::as_str) == Some("anthropic"),
                base: text("baseUrl").unwrap_or_default(),
                key,
                model: text("model").unwrap_or_default(),
                max_tokens: c.get("maxTokens").cloned().unwrap_or(json!(4000)),
                name,
            });
        }
    }
    out
}

/// GET /api/cloud.
pub fn cloud(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(cloud_status(&b.cfg(), &b.machine))
}

/// cloud.js cloudStatus.
pub fn cloud_status(cfg: &Value, m: &Machine) -> Value {
    let on = cfg.get("cloudHelpers").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({}));
    let list: Vec<Value> = PROVIDERS
        .iter()
        .map(|p| {
            let s = get(&on, p.id);
            let model = s.and_then(|s| get(s, "model")).filter(|v| truthy(Some(v))).cloned().unwrap_or(json!(p.model));
            json!({
                "id": p.id, "name": p.name, "keyFound": key_found(cfg, m, p.key), "apiKeyEnv": p.key, "keyPage": p.page,
                "enabled": s.and_then(|s| get(s, "enabled")) == Some(&json!(true)), "model": model, "models": p.models
            })
        })
        .collect();
    Value::Array(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_cleaned_as_node_cleans_them() {
        let p = clean_preset(&json!({ "id": "p0123abcd", "name": "  Tutor\u{1}  ", "brain": "qwen3:8b", "effort": "huge", "temperature": "3", "tools": ["memory", "nope", "memory"] }));
        assert_eq!(p, json!({ "id": "p0123abcd", "name": "Tutor", "instructions": "", "brain": "qwen3:8b", "effort": "", "temperature": 2, "tools": ["memory"] }));
        let q = clean_preset(&json!({ "id": "bad", "temperature": "" }));
        assert!(preset_id_ok(q["id"].as_str().unwrap()));
        assert_eq!(q["name"], "My preset");
        assert_eq!(q["temperature"], Value::Null);
        assert_eq!(q["tools"], "usual");
    }

    #[test]
    fn chat_ids_keep_letters_digits_and_dashes() {
        assert_eq!(safe_chat("work_1/../x-2"), "work1x-2");
    }
}
