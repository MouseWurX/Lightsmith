//! The first-run setup, filled from the brain: the hardware check (GET /api/hardware), the recommended set of models
//! for it (GET /api/models, the pack the hardware check names) and, on the last card, the calls that save the answers
//! and start the downloads. Pure functions, so the tests run them on a fake brain's answers.
use lightsmith_ui::screens::{Hardware, Setup};
use serde_json::{json, Map, Value};

/// What the model catalog offers this computer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub pack: String,
    /// Slots each model of the pack fills once it is downloaded (the brain's `equip`).
    pub slots: Map<String, Value>,
    pub voice: Option<String>,
    pub stt: Option<String>,
    pub vision: Option<String>,
    pub embed: Option<String>,
}

fn f(v: &Value, k: &str) -> f32 { v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32 }

pub fn apply_hardware(s: &mut Setup, hw: &Value) -> String {
    let vram = if hw.get("integrated").and_then(|i| i.as_bool()).unwrap_or(false) { 0.0 } else { f(hw, "vramGB") };
    s.hw = Hardware { gpu: hw.get("gpu").and_then(|g| g.as_str()).unwrap_or("").to_string(), vram_gb: vram, ram_gb: f(hw, "ramGB") };
    hw.get("suggestedPack").and_then(|p| p.as_str()).unwrap_or("cpu").to_string()
}

/// Fills card 5 and 6 from the catalog: the pack's main model first, then every other model that can be the main
/// one and fits this computer, and the capability sizes.
pub fn apply_models(s: &mut Setup, models: &Value, pack_id: &str) -> Plan {
    let list: Vec<&Value> = models.get("models").and_then(|m| m.as_array()).into_iter().flatten().collect();
    let by_id = |id: &str| list.iter().find(|m| m["id"] == id).copied();
    let pack = models.get("packs").and_then(|p| p.as_array()).into_iter().flatten().find(|p| p["id"] == pack_id).cloned().unwrap_or(Value::Null);
    let slots = pack.get("slots").and_then(|x| x.as_object()).cloned().unwrap_or_default();
    let with_slot = |slot: &str| slots.iter().find(|(_, v)| v.as_array().is_some_and(|a| a.iter().any(|x| x == slot))).map(|(k, _)| k.clone());
    let of_cat = |cat: &str| pack.get("models").and_then(|m| m.as_array()).into_iter().flatten().filter_map(|i| i.as_str()).find(|i| by_id(i).is_some_and(|m| m["category"] == cat)).map(str::to_string);
    let main = with_slot("bob");
    // What fits: VRAM on a graphics card, half the RAM on the processor alone.
    let room = if s.hw.vram_gb > 0.0 { s.hw.vram_gb } else { s.hw.ram_gb / 2.0 };
    let mut choices: Vec<(String, String, f32)> = Vec::new();
    let mut add = |m: &Value| {
        let id = m["id"].as_str().unwrap_or("").to_string();
        if !id.is_empty() && !choices.iter().any(|c| c.0 == id) { choices.push((id, m["name"].as_str().unwrap_or("").to_string(), f(m, "sizeGB"))); }
    };
    if let Some(m) = main.as_deref().and_then(by_id) { add(m); }
    let mut rest: Vec<&Value> = list.iter().copied().filter(|m| m["jobs"].as_array().is_some_and(|j| j.iter().any(|x| x == "bob"))
        && matches!(m["category"].as_str(), Some("chat" | "coding")) && f(m, "vramGB").max(f(m, "sizeGB")) <= room.max(1.0)).collect();
    rest.sort_by(|a, b| f(b, "sizeGB").total_cmp(&f(a, "sizeGB")));
    for m in rest.into_iter().take(12) { add(m); }
    s.choices = choices;
    s.model_id.clear();
    if let Some(first) = s.choices.first().map(|c| c.0.clone()) { s.choose(&first); }
    let plan = Plan { pack: pack_id.into(), voice: of_cat("speech"), stt: of_cat("voice"), vision: with_slot("eyes"), embed: of_cat("embed"), slots };
    let gb = |id: &Option<String>| id.as_deref().and_then(by_id).map(|m| f(m, "sizeGB")).unwrap_or(0.0);
    s.voice_gb = gb(&plan.voice);
    s.stt_gb = gb(&plan.stt);
    s.vision_gb = if plan.vision.as_deref() == Some(s.model_id.as_str()) { 0.0 } else { gb(&plan.vision) };
    s.wait = None;
    plan
}

/// The programs the picked models run on that are not here yet (public/equip.js enginesFor).
pub fn engines_for(ids: &[String], models: &Value) -> Vec<String> {
    let engines: Vec<&Value> = models.get("engines").and_then(|e| e.as_array()).into_iter().flatten().collect();
    let usable = |e: &&Value| e["available"] != json!(false);
    let mut out: Vec<String> = Vec::new();
    let mut add = |e: Option<&Value>| if let Some(e) = e { if e["installed"] != json!(true) && usable(&e) { let id = format!("engine:{}", e["id"].as_str().unwrap_or("")); if !out.contains(&id) { out.push(id); } } };
    for id in ids {
        let Some(m) = models["models"].as_array().into_iter().flatten().find(|m| m["id"] == id.as_str()) else { continue };
        if let Some(n) = m.get("needs").and_then(|n| n.as_str()) { add(engines.iter().copied().find(|e| e["name"] == n)); }
        if m["files"].as_array().is_some_and(|fs| fs.iter().any(|f| f["role"] == "gguf")) {
            let be = engines.iter().copied().find(|e| e["id"] == "brainengine");
            let lc = engines.iter().copied().find(|e| e["id"] == "llamacpp");
            let be_ok = be.is_some_and(|e| usable(&e));
            let lc_here = lc.is_some_and(|e| e["installed"] == json!(true));
            if be.is_some_and(|e| e["installed"] != json!(true)) && !(lc_here && !be_ok) { add(if be_ok { be } else { lc }); }
            else if be.is_none() && !lc_here { add(lc); }
        }
    }
    out
}

/// One call the last card makes: (route, body, privacy cards it confirms).
pub type Call = (&'static str, Value, &'static str);

/// What "Download" on the last card sends, in order. The data folder moves last: moving it restarts the brain.
pub fn finish_calls(s: &Setup, plan: &Plan, models: &Value, home_now: &str) -> Vec<Call> {
    let mut calls: Vec<Call> = vec![("/api/settings", json!({ "callMe": s.name.trim() }), "")];
    // The privacy card (7) is where web search is confirmed, so its answer carries that confirmation.
    calls.push(("/api/settings", json!({ "webSearch": s.web }), if s.web { "web-search" } else { "" }));
    let mut ids: Vec<String> = Vec::new();
    let mut push = |id: &Option<String>| if let Some(i) = id { if !ids.contains(i) { ids.push(i.clone()); } };
    push(&(!s.model_id.is_empty()).then(|| s.model_id.clone()));
    push(&plan.embed);
    if s.voice { push(&plan.voice); }
    if s.stt { push(&plan.stt); }
    if s.vision { push(&plan.vision); }
    let mut equip = Map::new();
    for id in &ids {
        let mut slots = plan.slots.get(id).cloned().unwrap_or(json!([]));
        if *id == s.model_id && !slots.as_array().is_some_and(|a| a.iter().any(|x| x == "bob")) {
            slots = json!(slots.as_array().cloned().unwrap_or_default().into_iter().chain([json!("bob")]).collect::<Vec<_>>());
        }
        if slots.as_array().is_some_and(|a| !a.is_empty()) { equip.insert(id.clone(), slots); }
    }
    let mut all = engines_for(&ids, models);
    all.extend(ids);
    if !all.is_empty() { calls.push(("/api/models/download", json!({ "ids": all, "equip": equip }), "")); }
    calls.push(("/api/settings", json!({ "setupDone": true }), ""));
    if !s.folder.trim().is_empty() && s.folder.trim() != home_now { calls.push(("/api/home", json!({ "folder": s.folder.trim(), "confirm": true }), "")); }
    calls
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn fake_models() -> Value {
        json!({
            "packs": [{ "id": "mid", "models": ["qwen3.6-35b-a3b-q3", "gemma4-e4b", "whisper-base-en", "kokoro-v1", "nomic-embed-text"],
                        "slots": { "gemma4-e4b": ["bob", "small", "eyes"], "whisper-base-en": ["voice"], "kokoro-v1": ["speech"], "nomic-embed-text": ["embed"], "qwen3.6-35b-a3b-q3": ["tinker"] } }],
            "models": [
                { "id": "gemma4-e4b", "name": "Gemma 4 E4B", "category": "chat", "jobs": ["bob", "eyes"], "sizeGB": 5.2, "vramGB": 6, "files": [{ "role": "gguf" }] },
                { "id": "qwen3.5-9b", "name": "Qwen3.5 9B", "category": "chat", "jobs": ["bob"], "sizeGB": 6.6, "vramGB": 8, "files": [{ "role": "gguf" }] },
                { "id": "qwen3.6-27b", "name": "Qwen3.6 27B", "category": "chat", "jobs": ["bob"], "sizeGB": 17.7, "vramGB": 19, "files": [{ "role": "gguf" }] },
                { "id": "whisper-base-en", "name": "Whisper", "category": "voice", "sizeGB": 0.15, "needs": "whisper.cpp" },
                { "id": "kokoro-v1", "name": "Kokoro", "category": "speech", "sizeGB": 0.354, "needs": "Kokoro voices" },
                { "id": "nomic-embed-text", "name": "Nomic", "category": "embed", "sizeGB": 0.27, "files": [{ "role": "gguf" }] }
            ],
            "engines": [
                { "id": "llamacpp", "name": "llama.cpp", "installed": false, "available": true },
                { "id": "brainengine", "name": "Brain Engine", "installed": false, "available": true },
                { "id": "whispercpp", "name": "whisper.cpp", "installed": false, "available": true },
                { "id": "kokoro", "name": "Kokoro voices", "installed": true, "available": true }
            ]
        })
    }

    #[test]
    fn hardware_and_models_fill_the_cards_and_finish_sends_the_answers() {
        let mut s = Setup { wait: Some("Checking".into()), ..Default::default() };
        let pack = apply_hardware(&mut s, &json!({ "gpu": "RTX 5070 Ti", "vramGB": 16, "ramGB": 32, "suggestedPack": "mid" }));
        assert_eq!((pack.as_str(), s.hw.vram_gb, s.tier()), ("mid", 16.0, "Medium models"));
        let models = fake_models();
        let plan = apply_models(&mut s, &models, &pack);
        assert_eq!(s.model_id, "gemma4-e4b", "the pack's main model comes first");
        assert!(s.choices.iter().any(|c| c.0 == "qwen3.5-9b") && !s.choices.iter().any(|c| c.0 == "qwen3.6-27b"), "{:?}", s.choices);
        assert_eq!(s.vision_gb, 0.0, "the main model already sees pictures");
        assert!(s.wait.is_none());
        s.choose("qwen3.5-9b");
        s.name = "Sam".into(); s.stt = true; s.web = true; s.folder = "/data/ls".into();
        let calls = finish_calls(&s, &plan, &models, "/home/x");
        assert_eq!(calls[0], ("/api/settings", json!({ "callMe": "Sam" }), ""));
        assert_eq!(calls[1], ("/api/settings", json!({ "webSearch": true }), "web-search"));
        let (route, dl, _) = &calls[2];
        assert_eq!(*route, "/api/models/download");
        assert_eq!(dl["ids"], json!(["engine:brainengine", "engine:whispercpp", "qwen3.5-9b", "nomic-embed-text", "whisper-base-en"]));
        assert_eq!(dl["equip"]["qwen3.5-9b"], json!(["bob"]));
        assert_eq!(dl["equip"]["whisper-base-en"], json!(["voice"]));
        assert_eq!(calls[3].1, json!({ "setupDone": true }));
        assert_eq!(calls[4], ("/api/home", json!({ "folder": "/data/ls", "confirm": true }), ""));
    }

    #[test]
    fn a_computer_without_a_graphics_card_gets_models_that_fit_in_ram() {
        let mut s = Setup::default();
        apply_hardware(&mut s, &json!({ "gpu": null, "vramGB": null, "ramGB": 16, "suggestedPack": "mid" }));
        apply_models(&mut s, &fake_models(), "mid");
        assert_eq!(s.tier(), "Processor only");
        assert!(s.choices.iter().all(|c| c.2 <= 8.0), "{:?}", s.choices);
    }
}
