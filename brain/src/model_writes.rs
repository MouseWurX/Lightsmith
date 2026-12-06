// Group "model-writes": the model shop's changes (src/server.js POST /api/models/*, models.js ModelShop) and the
// assistant presets (POST /api/presets, /api/presets/pick, presets.js).
//
// A cut-over group: Node holds its download list and settings in memory. The list and the downloads themselves are
// the shop's (shop.rs): inn/bob/downloads.json read once as Node holds it once started, then changed as ModelShop
// changes it. A pick that needs Maestro running or Chatterbox set up answers 501 before anything is saved. Picking a
// brain or model for a job saves settings.json through config::Settings.

use crate::config::{self, Machine, Settings};
use crate::js::{self, get, truthy};
use crate::models::{self, Ollama};
use crate::{brains, catalog, setup, Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::Path;

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}
fn id_of(b: &Value) -> String {
    js::string(get(b, "id"))
}
fn catalog_entry(cfg: &Value, id: &str) -> Option<Value> {
    catalog::current(cfg)["models"].as_array()?.iter().find(|m| m["id"] == *id).cloned()
}
fn not_local() -> Reply {
    Reply::err(403, "Downloads and settings can only be changed on this replicant matrix itself.")
}

/// POST /api/models/{cancel,pause,resume,move,remove,clear}: the shop's list buttons.
pub fn downloads(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let id = id_of(&bd);
    let shop = b.shop();
    match c.path.as_str() {
        "/api/models/pause" => Reply::ok(json!({ "ok": shop.pause(&id) })),
        "/api/models/resume" => match shop.resume(&id) {
            Ok(ok) => Reply::ok(json!({ "ok": ok })),
            Err(why) => Reply::err(501, &format!("not ported yet: {why}")),
        },
        "/api/models/cancel" => Reply::ok(json!({ "cancelled": shop.cancel(if truthy(get(&bd, "id")) { Some(id.as_str()) } else { None }) })),
        "/api/models/move" => {
            let before = if truthy(get(&bd, "before")) { Some(js::string(get(&bd, "before"))) } else { None };
            Reply::ok(json!({ "ok": shop.move_to(&id, before.as_deref()) }))
        }
        "/api/models/remove" => Reply::ok(json!({ "ok": shop.remove(&id) })),
        "/api/models/clear" => Reply::ok(json!({ "ok": shop.clear() })),
        _ => Reply::err(404, "not found"),
    }
}

/// POST /api/models/scan: the model folders walked again (ModelShop.scan) and what was found kept in
/// inn/bob/model-scan.json, as the shop and the brain pages read it.
pub fn scan(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let cfg = b.cfg();
    let files = models::scan(&cfg);
    let n = files.len();
    let found = json!({ "at": js::iso_time(js::now_ms()), "files": files });
    let _ = std::fs::write(Path::new(&js::string(get(&cfg, "dataDir"))).join("model-scan.json"), crate::saving::spaced(&found, 1));
    Reply::ok(json!({ "found": n }))
}

/// POST /api/models/download: the downloads put on the list and started when their turn comes (shop.rs), the slots
/// each fills once it is in (equip: the shop's equip plan), and the chat job that waits for the first (thenJob).
pub fn download(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let ids: Vec<String> = js::concat_list(get(&bd, "ids").filter(|v| truthy(Some(v))).or_else(|| get(&bd, "id").filter(|v| truthy(Some(v))))).iter().map(|v| js::string(Some(v))).collect();
    if ids.is_empty() {
        return Reply::err(400, "Nothing to download.");
    }
    let shop = b.shop();
    // What this port can't download yet answers 501 before the plan is kept.
    if let Some(why) = shop.refused(&ids) {
        return Reply::err(501, &format!("not ported yet: {why}"));
    }
    // 1.5.91: { modelId: [slot ids] }, filled when each is in. typeof null is 'object' too, and plans nothing.
    if let Some(eq) = get(&bd, "equip").filter(|v| v.is_object() || v.is_array()) {
        shop.plan_equip(eq);
    }
    let started = match shop.download(&ids) {
        Ok(v) => v,
        Err((status, why)) => return Reply::err(status, &why),
    };
    // 1.5.38: pressed from the chat's "Download it" button: that message waits in Tasks and runs once it's done.
    if let Some(Value::String(job)) = get(&bd, "thenJob") {
        b.desk().wait_for_download(job, &ids[..1]);
    }
    Reply::ok(started)
}

/// models.js resolveUse: "$model" and "$file:<role>" filled in. None is JavaScript's undefined.
fn resolve_use(u: &Value, model: Option<&Value>, files: &Map<String, Value>) -> Option<Value> {
    match u {
        Value::String(s) if s == "$model" => model.cloned(),
        Value::String(s) if s.starts_with("$file:") => files.get(&s[6..]).cloned(),
        Value::Array(a) => Some(Value::Array(a.iter().map(|x| resolve_use(x, model, files).unwrap_or(Value::Null)).collect())),
        Value::Object(o) => Some(Value::Object(o.iter().filter_map(|(k, v)| resolve_use(v, model, files).map(|x| (k.clone(), x))).collect())),
        other => Some(other.clone()),
    }
}

type Picked = Result<Map<String, Value>, Reply>;

fn conflict(msg: &str) -> Reply {
    Reply::err(409, msg)
}

/// ModelShop.use: make Bob use a model that is here.
fn use_model(m: &Machine, s: &mut Settings, id: &str) -> Picked {
    let cfg = s.cfg.clone();
    let entry = catalog_entry(&cfg, id).filter(|e| truthy(get(e, "use"))).ok_or_else(|| conflict("That model has nothing to switch to."))?;
    let scan = models::found(&cfg);
    let ollama = Ollama::read(&cfg);
    let st = models::status_of(&cfg, m, &scan, &entry, &ollama);
    if st["state"] != "installed" {
        return Err(conflict(&format!("{} isn't fully on this replicant matrix yet.", js::string(get(&entry, "name")))));
    }
    let pulled = st["where"].as_array().is_some_and(|w| w.iter().any(|x| x == "Ollama"));
    let located = st["located"].as_object().cloned().unwrap_or_default();
    let gguf = located.get("gguf").filter(|v| truthy(Some(v))).cloned();
    let mut model = get(&entry, "ollama").cloned();
    let mut extra = Map::new();
    if !pulled || (cfg["engine"] == "llamacpp" && gguf.is_some()) {
        model = Some(json!(id));
        if let Some(g) = &gguf {
            extra.insert("llamacpp".into(), json!({ "models": { id: g } }));
        }
    }
    let mut patch = match resolve_use(&entry["use"], model.as_ref(), &located) {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    };
    patch.extend(extra);
    save(s, &patch)?;
    if gguf.is_some() && !pulled && s.cfg["engine"] != "llamacpp" {
        patch.insert("needsEngine".into(), json!("llamacpp"));
    }
    Ok(patch)
}

fn save(s: &mut Settings, patch: &Map<String, Value>) -> Result<(), Reply> {
    s.save(&Value::Object(patch.clone())).map_err(|e| conflict(&e.to_string()))
}

/// ModelShop.setRole: which brain or model does a job.
pub fn set_role(m: &Machine, s: &mut Settings, job: &str, value: &str) -> Picked {
    let Some((_, _, _, kind)) = models::JOBS.iter().find(|j| j.0 == job).copied() else { return Err(conflict("No such job.")) };
    let cfg = s.cfg.clone();
    if kind == "llm" && value.is_empty() && job != "bob" {
        let patch = json!({ "models": { job: "" } }).as_object().cloned().unwrap_or_default();
        save(s, &patch)?;
        return Ok(patch);
    }
    if kind == "llm" {
        let roles = models::roles(&cfg, m);
        if !roles["options"]["llm"].as_array().is_some_and(|l| l.iter().any(|o| o["value"] == *value)) {
            return Err(conflict(&format!("{value} isn't on this replicant matrix.")));
        }
        let entry = catalog_entry(&cfg, value);
        let mut patch = json!({ "models": { job: value } }).as_object().cloned().unwrap_or_default();
        let in_ollama = Ollama::read(&cfg).has(value);
        let mut needs = false;
        if let Some(own) = config::clean_own_models(cfg.get("ownModels")).into_iter().find(|o| o["id"] == *value) {
            let file = if truthy(get(&own, "mmproj")) { json!({ "gguf": own["gguf"], "mmproj": own["mmproj"] }) } else { own["gguf"].clone() };
            patch.insert("llamacpp".into(), json!({ "models": { value: file } }));
            needs = cfg["engine"] != "llamacpp";
        }
        if let Some(entry) = entry {
            let loc = models::locate(&cfg, &models::found(&cfg), &entry);
            if let Some(g) = loc.get("gguf").filter(|v| truthy(Some(v))) {
                let file = match loc.get("mmproj").filter(|v| truthy(Some(v))) {
                    Some(mm) => json!({ "gguf": g, "mmproj": mm }),
                    None => g.clone(),
                };
                patch.insert("llamacpp".into(), json!({ "models": { value: file } }));
                if cfg["engine"] != "llamacpp" && !in_ollama {
                    needs = true;
                }
            }
        }
        save(s, &patch)?;
        if needs {
            patch.insert("needsEngine".into(), json!("llamacpp"));
        }
        return Ok(patch);
    }
    if (job == "image" || job == "video") && value.starts_with("maestro:") {
        let roles = models::roles(&cfg, m);
        if !roles["options"][kind].as_array().is_some_and(|l| l.iter().any(|o| o["value"] == *value)) {
            return Err(conflict("Maestro isn't running, or doesn't have that model."));
        }
        let ty = &value["maestro:".len()..];
        let patch = if job == "image" { json!({ "painter": { "engine": "maestro" }, "maestro": { "image": ty } }) } else { json!({ "maestro": { "video": ty } }) };
        let patch = patch.as_object().cloned().unwrap_or_default();
        save(s, &patch)?;
        return Ok(patch);
    }
    if job == "video" {
        save(s, json!({ "maestro": { "video": "" } }).as_object().unwrap())?;
    }
    let simple = |s: &mut Settings, patch: Value| -> Picked {
        let patch = patch.as_object().cloned().unwrap_or_default();
        save(s, &patch)?;
        Ok(patch)
    };
    if job == "image" && value == "comfy" {
        return simple(s, json!({ "painter": { "engine": "comfy" } }));
    }
    if job == "music" || job == "sfx" {
        return Ok(Map::new());
    }
    if job == "speech" && value == "chatterbox" {
        if !setup::voices_ready(&cfg, m).1 {
            return Err(conflict("Chatterbox isn't set up yet (Settings, Engines)."));
        }
        return simple(s, json!({ "tts": { "provider": "chatterbox" } }));
    }
    if job == "speech" && value == "windows" {
        return simple(s, json!({ "tts": { "provider": "" } }));
    }
    if job == "voice" {
        if let Some(name) = value.strip_prefix("ollama:") {
            if !(cfg.get("useOllama") == Some(&json!(true)) || cfg["engine"] == "ollama") {
                return Err(conflict("Ollama is off. Switch on \"Use Ollama too\" in Settings, Engines first."));
            }
            return simple(s, json!({ "stt": { "provider": "ollama", "model": name } }));
        }
    }
    let list: Vec<Value> = catalog::current(&cfg)["models"].as_array().cloned().unwrap_or_default();
    let hearer = list.iter().find(|m| models::can_hear(m) && (value == format!("be:{}", js::string(get(m, "id"))) || m["id"] == *value));
    if let (true, Some(h)) = (job == "voice", hearer) {
        let loc = models::locate(&cfg, &models::found(&cfg), h);
        if !truthy(loc.get("gguf")) || !truthy(loc.get("mmproj")) {
            return Err(conflict(&format!("{} isn't fully on this replicant matrix yet.", js::string(get(h, "name")))));
        }
        return simple(s, json!({ "stt": { "provider": "brainengine", "model": h["id"] } }));
    }
    let edits = |m: &Value| truthy(js::at(m, &["use", "painter", "sdcpp", "edit"]));
    let fits = list.iter().any(|m| m["id"] == *value && if kind == "edit" { edits(m) } else { m["category"] == *kind && !edits(m) });
    if !fits {
        return Err(conflict("That model doesn't do this job."));
    }
    use_model(m, s, value)
}

/// POST /api/models/role and /api/models/use.
pub fn pick(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let mut s = Settings::open(&b.home, &b.machine);
    let r = if c.path == "/api/models/role" {
        set_role(&b.machine, &mut s, &js::string(get(&bd, "job")), &js::string(get(&bd, "value")))
    } else {
        use_model(&b.machine, &mut s, &id_of(&bd))
    };
    match r {
        Ok(patch) => {
            let line = if c.path == "/api/models/role" { format!("{} -> {}", js::string(get(&bd, "job")), js::string(get(&bd, "value"))) } else { format!("now using {}", id_of(&bd)) };
            crate::logbook::log(&s.cfg, "settings", &line);
            let needs = patch.get("needsEngine").filter(|v| truthy(Some(v))).cloned().unwrap_or(Value::Null);
            Reply::ok(json!({ "ok": true, "patch": patch, "needsEngine": needs, "restart": false }))
        }
        Err(r) => r,
    }
}

/// POST /api/presets: the switch and the whole list, saved whole (replaceSettings); answers the presets view.
pub fn presets(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Presets can only be changed on this replicant matrix itself.");
    }
    let bd = body(c);
    let mut patch = Map::new();
    if let Some(on @ Value::Bool(_)) = get(&bd, "on") {
        patch.insert("chatPresets".into(), on.clone());
    }
    if let Some(list @ Value::Array(_)) = get(&bd, "list") {
        patch.insert("presetList".into(), list.clone());
    }
    if !patch.is_empty() {
        let mut s = Settings::open(&b.home, &b.machine);
        if let Err(e) = s.replace(&Value::Object(patch.clone())) {
            return Reply::err(409, &e.to_string());
        }
        let mut line = String::from("assistant presets: ");
        if let Some(on) = patch.get("chatPresets") {
            line.push_str(&format!("switch {}", if on == &json!(true) { "on" } else { "off" }));
        }
        if patch.contains_key("presetList") {
            line.push_str(&format!(" {} saved", brains::clean_preset_list(s.cfg.get("presetList")).len()));
        }
        crate::logbook::log(&s.cfg, "settings", line.trim());
    }
    brains::presets(b, &Call::get("/api/presets"))
}

/// POST /api/presets/pick: this chat's preset (presets.js pickPreset), in inn/bob/chat-presets.json.
pub fn preset_pick(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let bd = body(c);
    if cfg.get("chatPresets") != Some(&json!(true)) {
        return Reply::err(409, "Assistant presets are off. Switch them on in Settings, Bob himself.");
    }
    let chat = brains::safe_chat(&js::string_or_empty(get(&bd, "sessionId")));
    if chat.is_empty() {
        return Reply::err(400, "Which chat?");
    }
    let want = js::string_or_empty(get(&bd, "id"));
    let list = brains::clean_preset_list(cfg.get("presetList"));
    if !want.is_empty() && !list.iter().any(|p| p["id"] == *want) {
        return Reply::err(400, "That preset is gone. Pick another one.");
    }
    let mut picks = brains::read_picks(&cfg);
    js::normalize(&mut picks);
    let mut picks = picks.as_object().cloned().unwrap_or_default();
    if want.is_empty() {
        picks.shift_remove(&chat);
    } else {
        picks.insert(chat, json!(want));
    }
    let mut kept = Value::Object(picks.into_iter().filter(|(_, v)| list.iter().any(|p| p["id"] == *v)).collect());
    js::normalize(&mut kept);
    let kept: Map<String, Value> = {
        let o = kept.as_object().cloned().unwrap_or_default();
        let skip = o.len().saturating_sub(2000);
        o.into_iter().skip(skip).collect()
    };
    let f = Path::new(cfg["dataDir"].as_str().unwrap_or("")).join("chat-presets.json");
    let part = Path::new(&format!("{}.part", js::ps(&f))).to_path_buf();
    let written = f.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::write(&part, crate::saving::compact(&Value::Object(kept)))).and_then(|_| std::fs::rename(&part, &f));
    if let Err(e) = written {
        return Reply::err(400, &e.to_string());
    }
    let preset = if want.is_empty() { Value::Null } else { list.into_iter().find(|p| p["id"] == *want).unwrap_or(Value::Null) };
    let named = if preset.is_null() { "none".to_string() } else { format!("\"{}\"", js::string(preset.get("name"))) };
    crate::logbook::log(&cfg, "settings", &format!("chat {}: preset {named}", js::slice(&js::string_or_empty(get(&bd, "sessionId")), 40)));
    Reply::ok(json!({ "picked": preset.get("id").cloned().unwrap_or(json!("")), "preset": preset }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn use_fills_model_and_files() {
        let files: Map<String, Value> = json!({ "gguf": "/m/a.gguf" }).as_object().cloned().unwrap();
        let u = json!({ "models": { "bob": "$model" }, "llamacpp": { "x": "$file:gguf", "y": "$file:mmproj" }, "list": ["$file:mmproj", 1] });
        let r = resolve_use(&u, Some(&json!("a")), &files).unwrap();
        assert_eq!(r, json!({ "models": { "bob": "a" }, "llamacpp": { "x": "/m/a.gguf" }, "list": [null, 1] }));
        assert_eq!(resolve_use(&json!("$model"), None, &files), None);
    }
}
