// Cloud brains: chat models that answer from a company's servers instead of this computer. Off by default (the
// "Cloud brains" switch, `cloudBrains`), which shows a privacy card before it turns on. With it on, a cloud brain can
// be made the main brain (Models, Cloud); the chat turn then sends each request to that service (agent/remote.rs)
// instead of Lamplight, and says at the start of each turn where the chat is going.
//
//   GET  /api/cloud-brains       the list, each with where the data goes, whether it is an open model, and its key
//   POST /api/cloud-brains/use   {id}: makes it the main brain
//
// The addresses are fixed here, so a settings file can't send your chats somewhere else (as Bob's cloud.js). Keys are
// the user's own, read from the environment or Settings, Keys, only when a request is sent. Facts below were checked
// on Dec 6-7 2026 (the sources are in docs/handoffs/cloud-brains.md); the model ids can change, so each one also says
// when it was checked.
//
// Bob had cloud helpers only (one job handed to a paid service, brains.rs `cloud`); a cloud model as the chat brain
// is new in Lightsmith.

use crate::agent::remote::{Remote, Style};
use crate::config::{key_saved, Settings};
use crate::js::{self, get, truthy};
use crate::{Brain, Call, Machine, Reply};
use serde_json::{json, Value};

/// The setting that lets cloud brains be used at all.
pub const SWITCH: &str = "cloudBrains";
/// The id of its privacy card (settings_write.rs privacy_gate).
pub const PRIVACY_ID: &str = "cloud-brains";
/// Every cloud brain's id starts with this; the rest is "<service>/<model>".
pub const PREFIX: &str = "cloud:";

/// One company's API.
pub struct Service {
    pub id: &'static str,
    pub name: &'static str,
    /// Up to the API version, https only.
    pub base: &'static str,
    /// The name the key is kept under (environment or Settings, Keys).
    pub key: &'static str,
    pub key_page: &'static str,
    /// Where the words go, as one sentence.
    pub to: &'static str,
    pub style: Style,
}

pub const SERVICES: &[Service] = &[
    Service { id: "deepseek", name: "DeepSeek", base: "https://api.deepseek.com", key: "DEEPSEEK_API_KEY", key_page: "https://platform.deepseek.com/api_keys", to: "DeepSeek's servers in China (api.deepseek.com).", style: Style::DeepSeek },
    Service { id: "qwen", name: "Alibaba Cloud (Qwen)", base: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", key: "DASHSCOPE_API_KEY", key_page: "https://modelstudio.console.alibabacloud.com/", to: "Alibaba Cloud Model Studio, international region in Singapore (dashscope-intl.aliyuncs.com).", style: Style::Qwen },
    Service { id: "gemini", name: "Google (Gemini)", base: "https://generativelanguage.googleapis.com/v1beta/openai", key: "GEMINI_API_KEY", key_page: "https://aistudio.google.com/apikey", to: "Google's servers (generativelanguage.googleapis.com).", style: Style::Gemini },
    Service { id: "minimax", name: "MiniMax", base: "https://api.minimax.io/v1", key: "MINIMAX_API_KEY", key_page: "https://platform.minimax.io/", to: "MiniMax's servers (api.minimax.io).", style: Style::MiniMax },
    Service { id: "openrouter", name: "OpenRouter", base: "https://openrouter.ai/api/v1", key: "OPENROUTER_API_KEY", key_page: "https://openrouter.ai/keys", to: "OpenRouter in the United States, which passes it to the company that runs the model.", style: Style::OpenRouter },
];

/// One cloud brain.
pub struct CloudBrain {
    pub service: &'static str,
    /// The id the service knows.
    pub model: &'static str,
    pub name: &'static str,
    /// The weights' licence when they are published ("" when the model is cloud only).
    pub licence: &'static str,
    /// Published weights: the model can also run privately, on this computer or a rented server.
    pub open: bool,
    /// Extra words for the row, when needed.
    pub note: &'static str,
    /// When the id and licence were last checked.
    pub checked: &'static str,
}

pub const BRAINS: &[CloudBrain] = &[
    CloudBrain { service: "deepseek", model: "deepseek-flash", name: "DeepSeek V4.1 Flash", licence: "MIT", open: true, note: "", checked: "2026-12-07" },
    CloudBrain { service: "deepseek", model: "deepseek-v4-pro", name: "DeepSeek V4 Pro", licence: "", open: false, note: "Licence of its weights not checked yet.", checked: "2026-12-07" },
    CloudBrain { service: "qwen", model: "qwen4-max", name: "Qwen 4 Max", licence: "", open: false, note: "", checked: "2026-12-07" },
    CloudBrain { service: "qwen", model: "qwen3.8-flash", name: "Qwen 3.8 Flash (Flash-Next)", licence: "Qwen Community 1.0", open: true, note: "", checked: "2026-12-07" },
    CloudBrain { service: "gemini", model: "gemini-4-neon", name: "Gemini 4 Neon", licence: "", open: false, note: "", checked: "2026-12-07" },
    CloudBrain { service: "gemini", model: "gemini-4-hydrogen", name: "Gemini 4 Hydrogen", licence: "", open: false, note: "", checked: "2026-12-07" },
    CloudBrain { service: "gemini", model: "gemini-4-carbon", name: "Gemini 4 Carbon", licence: "", open: false, note: "", checked: "2026-12-07" },
    CloudBrain { service: "minimax", model: "MiniMax-M3.1-Flash", name: "MiniMax M3.1 Flash", licence: "MiniMax Community", open: true, note: "Its licence may not allow commercial use; read it before relying on it.", checked: "2026-12-07" },
    CloudBrain { service: "minimax", model: "MiniMax-M4", name: "MiniMax M4", licence: "", open: false, note: "Whether its weights are published was not checked yet.", checked: "2026-12-07" },
    CloudBrain { service: "openrouter", model: "tencent/hy4-preview", name: "Tencent Hy4 preview", licence: "Apache 2.0", open: true, note: "Tencent has no international chat address we could confirm, so this goes through OpenRouter.", checked: "2026-12-07" },
];

pub fn is_cloud(model: &str) -> bool {
    model.starts_with(PREFIX)
}

pub fn id_of(b: &CloudBrain) -> String {
    format!("{PREFIX}{}/{}", b.service, b.model)
}

pub fn service(id: &str) -> Option<&'static Service> {
    SERVICES.iter().find(|s| s.id == id)
}

/// The cloud brain an id names, with its service.
pub fn find(id: &str) -> Option<(&'static CloudBrain, &'static Service)> {
    let rest = id.strip_prefix(PREFIX)?;
    let (svc, model) = rest.split_once('/')?;
    let b = BRAINS.iter().find(|b| b.service == svc && b.model == model)?;
    Some((b, service(svc)?))
}

pub fn on(cfg: &Value) -> bool {
    cfg.get(SWITCH) == Some(&Value::Bool(true))
}

/// The words the chat shows at the start of each turn on a cloud brain: where it goes, and whether it can run
/// privately instead.
pub fn where_line(b: &CloudBrain, s: &Service) -> String {
    let private = if b.open {
        format!(" {} is an open model ({}), so it can also run privately on your own hardware or rented server.", b.name, b.licence)
    } else {
        format!(" {} runs only in the cloud; there is no private way to run it.", b.name)
    };
    format!("{} is a cloud brain: this chat, its files and tool results are sent to {}{private}", b.name, s.to)
}

/// What the chat turn needs to reach a cloud brain, or why it can't. `key` reads a key by its name (the environment
/// first, then Settings, Keys); it is asked only here, when a request is about to be sent.
pub fn remote(cfg: &Value, id: &str, key: &dyn Fn(&str) -> String) -> Result<Remote, String> {
    // The serverless thread adds rented Lamplight endpoints here ("serverless:..." ids, Style::Lamplight).
    let Some((b, s)) = find(id) else { return Err(format!("{id} is not a cloud brain Lightsmith knows")) };
    if !on(cfg) {
        return Err(format!("{} is a cloud brain, and Cloud brains is off in Settings. Turn it on there, or pick a brain on this computer in Models.", b.name));
    }
    let k = key(s.key);
    if js::trim(&k).is_empty() {
        return Err(format!("{} needs your {} key ({}). Add it in Settings, Keys; you get one at {}.", b.name, s.name, s.key, s.key_page));
    }
    Ok(Remote { name: s.name.to_string(), base: s.base.to_string(), key: k, model: b.model.to_string(), style: s.style, extra: Default::default() })
}

/// The list as GET /api/cloud-brains answers it.
pub fn list(cfg: &Value, m: &Machine) -> Value {
    let main = cfg.pointer("/models/bob").and_then(Value::as_str).unwrap_or("");
    let brains: Vec<Value> = BRAINS
        .iter()
        .filter_map(|b| {
            let s = service(b.service)?;
            let id = id_of(b);
            Some(json!({
                "id": id, "name": b.name, "service": s.name, "model": b.model, "to": s.to, "open": b.open, "licence": b.licence,
                "note": b.note, "checked": b.checked, "keyFound": key_saved(cfg, m, s.key), "keyName": s.key, "keyPage": s.key_page,
                "inUse": main == id, "where": where_line(b, s)
            }))
        })
        .collect();
    json!({ "on": on(cfg), "brains": brains })
}

/// GET /api/cloud-brains.
pub fn get_list(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(list(&b.cfg(), &b.machine))
}

/// POST /api/cloud-brains/use {id}: the main brain becomes this cloud brain. Only on this computer, only with the
/// switch on and the key there.
pub fn use_brain(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "The main brain can only be changed on this computer itself.");
    }
    let id = js::string_or_empty(c.body.as_ref().and_then(|v| get(v, "id")));
    let mut s = Settings::open(&b.home, &b.machine);
    let Some((brain, svc)) = find(&id) else { return Reply::err(404, "No such cloud brain.") };
    if !on(&s.cfg) {
        return Reply::err(409, "Cloud brains is off. Turn it on in Settings first.");
    }
    if !key_saved(&s.cfg, &b.machine, svc.key) {
        return Reply::err(409, &format!("Add your {} key ({}) in Settings, Keys first.", svc.name, svc.key));
    }
    let mut models = js::spread(get(&s.cfg, "models"));
    models.insert("bob".into(), json!(id));
    if let Err(e) = s.save(&json!({ "models": Value::Object(models) })) {
        return Reply::err(409, &e.to_string());
    }
    crate::logbook::log(&s.cfg, "settings", &format!("now using {id}"));
    Reply::ok(json!({ "ok": true, "id": id, "where": where_line(brain, svc) }))
}

/// The privacy card shown before the switch turns on, in the shape of the other cards (bob-tables.json
/// privacyServices).
pub fn privacy_card() -> Value {
    json!({
        "name": "Cloud brains",
        "sends": "Everything the chat brain reads: your messages, the chat so far, files and pages it opens, and tool results.",
        "to": "The company whose model you pick in Models, Cloud. Each one names where it sends your chats.",
        "sees": "That company can read and keep what is sent, under its own terms. Your key identifies you to it.",
        "tips": [
            { "text": "Qwen 4 Max and Gemini run only in the cloud. DeepSeek V4.1 Flash, Qwen 3.8 Flash, Hy4 and MiniMax M3.1 Flash are open models, so they can also run privately.", "source": "docs/handoffs/cloud-brains.md", "checked": "2026-12-07" }
        ],
        "advice": [
            "Keep a brain on this computer for private work, and switch to a cloud brain only for chats you are happy to share.",
            "Don't send passwords or private documents to a cloud brain."
        ]
    })
}

/// Whether a request to change settings turns cloud brains on.
pub fn turning_on(b: &Value, cfg: &Value) -> bool {
    truthy(get(b, SWITCH)) && get(b, SWITCH) == Some(&Value::Bool(true)) && !on(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(k: &str) -> String {
        if k == "GEMINI_API_KEY" {
            "g-key".into()
        } else {
            String::new()
        }
    }

    #[test]
    fn every_brain_has_a_service_and_a_unique_id_and_https() {
        let mut ids: Vec<String> = BRAINS.iter().map(id_of).collect();
        for id in &ids {
            assert!(find(id).is_some(), "{id}");
        }
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), BRAINS.len());
        for s in SERVICES {
            assert!(s.base.starts_with("https://"), "{}", s.id);
        }
        for b in BRAINS {
            assert_eq!(b.open, !b.licence.is_empty(), "{}: open models name their licence", b.name);
        }
    }

    #[test]
    fn a_cloud_brain_needs_the_switch_and_its_key() {
        let off = json!({});
        assert!(remote(&off, "cloud:gemini/gemini-4-neon", &keys).unwrap_err().contains("Cloud brains is off"));
        let on = json!({ "cloudBrains": true });
        let r = remote(&on, "cloud:gemini/gemini-4-neon", &keys).unwrap();
        assert_eq!((r.model.as_str(), r.style), ("gemini-4-neon", Style::Gemini));
        let e = remote(&on, "cloud:qwen/qwen4-max", &keys).unwrap_err();
        assert!(e.contains("DASHSCOPE_API_KEY") && !e.contains("g-key"), "{e}");
        assert!(remote(&on, "cloud:gemini/not-a-model", &keys).is_err());
    }

    #[test]
    fn qwen4_max_goes_through_the_qwen4_effort_rule() {
        // The chat builds a cloud brain's body like any other; Qwen 4 Max's id names Qwen 4, so request.rs adds its
        // reasoning_effort (never the maximum) and refuses a request without one.
        assert_eq!(crate::agent::request::family_of("cloud:qwen/qwen4-max"), Some("qwen4"));
    }

    #[test]
    fn cloud_only_brains_say_so_and_open_ones_say_they_can_run_privately() {
        let (b, s) = find("cloud:qwen/qwen4-max").unwrap();
        assert!(where_line(b, s).contains("runs only in the cloud"));
        assert!(where_line(b, s).contains("Singapore"));
        let (b, s) = find("cloud:deepseek/deepseek-flash").unwrap();
        assert!(where_line(b, s).contains("open model (MIT)"));
        assert!(where_line(b, s).contains("China"));
    }

    #[test]
    fn turning_on_is_only_false_to_true() {
        assert!(turning_on(&json!({ "cloudBrains": true }), &json!({})));
        assert!(!turning_on(&json!({ "cloudBrains": true }), &json!({ "cloudBrains": true })));
        assert!(!turning_on(&json!({ "cloudBrains": false }), &json!({})));
    }
}
