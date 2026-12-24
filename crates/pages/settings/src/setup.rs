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

/// The graphics card's name: the brain sends the card as { name, vramGB, ... }.
fn gpu_name(hw: &Value) -> String {
    let g = &hw["gpu"];
    g.as_str().or_else(|| g["name"].as_str()).unwrap_or("").to_string()
}

pub fn apply_hardware(s: &mut Setup, hw: &Value) -> String {
    let vram = if hw.get("integrated").and_then(|i| i.as_bool()).unwrap_or(false) { 0.0 } else { f(hw, "vramGB") };
    s.hw = Hardware { gpu: gpu_name(hw), vram_gb: vram, ram_gb: f(hw, "ramGB") };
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
    let room = (if s.hw.vram_gb > 0.0 { s.hw.vram_gb } else { s.hw.ram_gb / 2.0 }).max(1.0);
    let is_here = |m: &Value| m["status"]["state"] == "installed";
    // What a model still takes: nothing when it is here, its missing files when part of it is.
    let left = |m: &Value| if is_here(m) { 0.0 } else { m["id"].as_str().and_then(|i| models["left"][i].as_f64()).map_or(f(m, "sizeGB"), |g| g as f32) };
    let partly = |m: &Value| m["status"]["located"]["gguf"].is_string();
    let chats = |m: &Value| m["jobs"].as_array().is_some_and(|j| j.iter().any(|x| x == "bob")) && matches!(m["category"].as_str(), Some("chat" | "coding")) || m["ownFile"].is_string();
    // On this computer first: the pack's main model, then the ones that fit, largest first, then the rest, smallest
    // first. A file the catalog doesn't know is offered by its name and added to your models when you finish.
    let mut here: Vec<(bool, bool, f32, String, String, f32)> = Vec::new();
    for m in list.iter().copied().filter(|m| chats(m) && m["status"]["gone"] != json!(true) && (is_here(m) || partly(m))) {
        let id = m["id"].as_str().unwrap_or("").to_string();
        let need = Some(f(m, "vramGB")).filter(|v| *v > 0.0).unwrap_or(f(m, "sizeGB"));
        here.push((main.as_deref() == Some(id.as_str()), need <= room, need, id, m["name"].as_str().unwrap_or("").to_string(), left(m)));
    }
    for x in models.get("extras").and_then(|e| e.as_array()).into_iter().flatten().filter(|x| can_chat(x)) {
        let gb = f(x, "size") / 1e9;
        here.push((false, gb <= room, gb, format!("{FILE}{}", x["path"].as_str().unwrap_or("")), stem(x["name"].as_str().unwrap_or("")), 0.0));
    }
    here.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(if a.1 { b.2.total_cmp(&a.2) } else { a.2.total_cmp(&b.2) }));
    // The recommended set names one model; a newer generation of the same family that is already here, complete, that
    // fits this computer and isn't a much smaller one is the better default (Qwen 4 35B over Qwen3.6 35B). Between
    // several, the newest, then one that wasn't altered, then the largest.
    let all_ram = s.hw.vram_gb + (s.hw.ram_gb - 6.0).max(0.0);
    if let Some((family, base, params)) = here.first().and_then(|h| generation(&h.4)) {
        let rank = |h: &(bool, bool, f32, String, String, f32)| {
            let (f, g, p) = generation(&h.4)?;
            let fits = h.1 || (mixture(&h.4) && h.2 <= all_ram);
            (f == family && g > base && p >= params / 2.0 && fits && h.5 <= 0.0).then(|| (g, !altered(&h.4), h.2))
        };
        let best = here.iter().enumerate().filter_map(|(i, h)| rank(h).map(|r| (i, r))).max_by(|(i, a), (j, b)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2)).then(j.cmp(i)));
        if let Some((i, _)) = best {
            let h = here.remove(i);
            here.insert(0, h);
        }
    }
    let mut choices: Vec<(String, String, f32)> = here.into_iter().map(|h| (h.3, h.4, h.5)).collect();
    s.here = choices.iter().map(|c| c.0.clone()).collect();
    let mut add = |m: &Value| {
        let id = m["id"].as_str().unwrap_or("").to_string();
        if !id.is_empty() && !choices.iter().any(|c| c.0 == id) { choices.push((id, m["name"].as_str().unwrap_or("").to_string(), left(m))); }
    };
    if let Some(m) = main.as_deref().and_then(by_id) { add(m); }
    let mut rest: Vec<&Value> = list.iter().copied().filter(|m| chats(m) && m["status"]["gone"] != json!(true) && m["notYet"].as_str().unwrap_or("").is_empty() && f(m, "vramGB").max(f(m, "sizeGB")) <= room).collect();
    rest.sort_by(|a, b| f(b, "sizeGB").total_cmp(&f(a, "sizeGB")));
    for m in rest.into_iter().take(12) { add(m); }
    s.choices = choices;
    // Your own pick stays when the list is read again after the drive search.
    if !(s.picked && s.choices.iter().any(|c| c.0 == s.model_id)) {
        s.model_id.clear();
        s.picked = false;
    }
    let first = if s.model_id.is_empty() { s.choices.first().map(|c| c.0.clone()) } else { Some(s.model_id.clone()) };
    if let Some(id) = first { s.choose(&id); }
    let plan = Plan { pack: pack_id.into(), voice: of_cat("speech"), stt: of_cat("voice"), vision: with_slot("eyes"), embed: of_cat("embed"), slots };
    let gb = |id: &Option<String>| id.as_deref().and_then(by_id).map(left).unwrap_or(0.0);
    s.voice_gb = gb(&plan.voice);
    s.stt_gb = gb(&plan.stt);
    s.search_gb = gb(&plan.embed);
    s.vision_gb = if plan.vision.as_deref() == Some(s.model_id.as_str()) { 0.0 } else { gb(&plan.vision) };
    s.wait = None;
    refresh_engines(s, &plan, models);
    plan
}

/// A model name's family, generation and billions of parameters: "Qwen3.6 35B-A3B" is ("qwen", 3.6, 35.0). None when
/// the name gives no generation or size.
fn generation(name: &str) -> Option<(String, f32, f32)> {
    let n = name.to_lowercase();
    let family: String = n.chars().take_while(|c| c.is_alphabetic()).collect();
    let rest = n[family.len()..].trim_start_matches([' ', '-', '_']);
    let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let rest = &rest[number.len()..];
    if family.is_empty() || rest.starts_with('b') { return None; }
    let params = rest.split([' ', '-', '_', '(', ')']).find_map(|w| w.strip_suffix('b').and_then(|w| w.parse::<f32>().ok()))?;
    Some((family, number.parse().ok()?, params))
}

/// A mixture of experts ("35B-A3B"): its experts can sit in RAM, so it may be larger than the card.
fn mixture(name: &str) -> bool {
    name.to_lowercase().split([' ', '-', '_']).any(|w| w.strip_prefix('a').and_then(|w| w.strip_suffix('b')).is_some_and(|w| w.parse::<f32>().is_ok()))
}

/// A build with its refusals cut out: offered, never picked over the original.
fn altered(name: &str) -> bool { let n = name.to_lowercase(); ["abliterated", "heretic", "uncensored"].iter().any(|w| n.contains(w)) }

/// The id of a choice that is a file on this computer the catalog doesn't know.
const FILE: &str = "file:";

fn stem(name: &str) -> String { name.rsplit_once('.').map_or(name, |(a, _)| a).to_string() }

/// A found file that can be the default model: a GGUF for chat, coding or pictures, not a picture reader file, a search model, a draft,
/// or a later part of a split one.
fn can_chat(x: &Value) -> bool {
    let n = x["name"].as_str().unwrap_or("").to_lowercase();
    let later_part = n.rsplit_once("-of-").is_some_and(|(a, _)| a.rsplit('-').next().is_some_and(|p| p.parse::<u32>().is_ok_and(|p| p > 1)));
    n.ends_with(".gguf") && matches!(x["kind"].as_str(), Some("chat" | "coding" | "vision")) && !later_part && !["mmproj", "embed", "draft", "rerank", "bge-", "imatrix"].iter().any(|w| n.contains(w))
}

/// The models the last card sets up, in order: the default one, document search, then the capabilities that are on.
fn picked_ids(s: &Setup, plan: &Plan) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    let mut push = |id: &Option<String>| if let Some(i) = id { if !ids.contains(i) { ids.push(i.clone()); } };
    push(&(!s.model_id.is_empty()).then(|| s.model_id.clone()));
    push(&plan.embed);
    if s.voice { push(&plan.voice); }
    if s.stt { push(&plan.stt); }
    if s.vision { push(&plan.vision); }
    ids
}

/// The size of the programs the picks still need, for the total.
pub fn refresh_engines(s: &mut Setup, plan: &Plan, models: &Value) {
    let need = engines_for(&picked_ids(s, plan), models);
    s.engine_gb = models["engines"].as_array().into_iter().flatten().filter(|e| need.contains(&format!("engine:{}", e["id"].as_str().unwrap_or("")))).map(|e| f(e, "sizeGB")).sum();
}

/// The programs the picked models run on that are not here yet (public/equip.js enginesFor).
pub fn engines_for(ids: &[String], models: &Value) -> Vec<String> {
    let engines: Vec<&Value> = models.get("engines").and_then(|e| e.as_array()).into_iter().flatten().collect();
    let usable = |e: &&Value| e["available"] != json!(false);
    let mut out: Vec<String> = Vec::new();
    let mut add = |e: Option<&Value>| if let Some(e) = e { if e["installed"] != json!(true) && usable(&e) { let id = format!("engine:{}", e["id"].as_str().unwrap_or("")); if !out.contains(&id) { out.push(id); } } };
    for id in ids {
        let file = json!({ "files": [{ "role": "gguf" }] });
        let own = id.starts_with(FILE) || id.starts_with("own-");
        let known = models["models"].as_array().into_iter().flatten().find(|m| m["id"] == id.as_str());
        let Some(m) = (if own { Some(&file) } else { known }) else { continue };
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

/// What the last card sends, in order. The data folder moves last: moving it restarts the brain.
pub fn finish_calls(s: &Setup, plan: &Plan, models: &Value, home_now: &str) -> Vec<Call> {
    let mut calls: Vec<Call> = Vec::new();
    if !s.name.trim().is_empty() || !s.skipped { calls.push(("/api/settings", json!({ "callMe": s.name.trim() }), "")); }
    // The default model when it is a file the catalog doesn't know, one of your own, or one found outside the
    // models folder: picked by itself, nothing to download. `run` fills in the id of a file it adds.
    let entry = |id: &str| models["models"].as_array().into_iter().flatten().find(|m| m["id"] == id);
    let direct = |id: &str| id.starts_with(FILE) || entry(id).is_some_and(|m| m["status"]["state"] == "installed" && (m["ownFile"].is_string() || m["status"]["located"].as_object().is_none_or(|l| l.is_empty())));
    let mut use_main = || {
        if let Some(path) = s.model_id.strip_prefix(FILE) {
            calls.push(("/api/own-models", json!({ "gguf": path, "name": s.model }), ""));
            calls.push(("/api/models/role", json!({ "job": "bob", "value": ADDED }), ""));
        } else {
            calls.push(("/api/models/role", json!({ "job": "bob", "value": s.model_id }), ""));
        }
    };
    if s.skipped {
        // Nothing is downloaded, but a model that is here is still made the default one.
        if entry(&s.model_id).is_some_and(|m| m["status"]["state"] == "installed") || s.model_id.starts_with(FILE) { use_main(); }
        calls.push(("/api/settings", json!({ "setupDone": true }), ""));
        return calls;
    }
    let main_direct = direct(&s.model_id);
    if main_direct { use_main(); }
    // The privacy card (7) is where web search is confirmed, so its answer carries that confirmation.
    calls.push(("/api/settings", json!({ "webSearch": s.web }), if s.web { "web-search" } else { "" }));
    let picked = picked_ids(s, plan);
    let engines = engines_for(&picked, models);
    // Models that are here go first: their downloads end at once and fill their slots.
    let (here, missing): (Vec<String>, Vec<String>) = picked.into_iter().filter(|i| !direct(i)).partition(|i| entry(i).is_some_and(|m| m["status"]["state"] == "installed"));
    let mut equip = Map::new();
    for id in here.iter().chain(&missing) {
        let mut slots = plan.slots.get(id).cloned().unwrap_or(json!([]));
        if *id == s.model_id && !slots.as_array().is_some_and(|a| a.iter().any(|x| x == "bob")) {
            slots = json!(slots.as_array().cloned().unwrap_or_default().into_iter().chain([json!("bob")]).collect::<Vec<_>>());
        } else if *id != s.model_id {
            // The pack's main model may still be here for another job: it doesn't take the default one's place.
            slots = json!(slots.as_array().into_iter().flatten().filter(|x| **x != "bob").collect::<Vec<_>>());
        }
        if slots.as_array().is_some_and(|a| !a.is_empty()) { equip.insert(id.clone(), slots); }
    }
    let all: Vec<String> = here.into_iter().chain(engines).chain(missing).collect();
    if !all.is_empty() { calls.push(("/api/models/download", json!({ "ids": all, "equip": equip }), "")); }
    calls.push(("/api/settings", json!({ "setupDone": true }), ""));
    if !s.folder.trim().is_empty() && s.folder.trim() != home_now { calls.push(("/api/home", json!({ "folder": s.folder.trim(), "confirm": true }), "")); }
    calls
}

/// Stands for the id the brain gives a file added by the call before.
const ADDED: &str = "\u{1}added";

/// Makes the calls in order. `send` answers (status, body); the first refusal stops it, except a file that is on the
/// list already (setup run a second time), whose id is looked up.
pub fn run(calls: Vec<Call>, mut send: impl FnMut(&str, &str, Option<&Value>, &str) -> Result<(u16, Value), String>) -> Result<(), String> {
    let mut added = String::new();
    for (route, mut body, ok) in calls {
        if body["value"] == ADDED { body["value"] = json!(added); }
        let (status, v) = send("POST", route, Some(&body), ok)?;
        if route == "/api/own-models" {
            added = v["added"]["id"].as_str().unwrap_or("").to_string();
            if added.is_empty() {
                let (_, m) = send("GET", "/api/models", None, "")?;
                added = m["models"].as_array().into_iter().flatten().find(|x| x["ownFile"] == body["gguf"]).and_then(|x| x["id"].as_str()).unwrap_or("").to_string();
            }
            if !added.is_empty() { continue; }
        }
        if let Some(why) = crate::client::refusal(status, &v) { return Err(why); }
    }
    Ok(())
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

    /// The first real run (Dec 23): the recommended model was on the PC and setup offered to download it again.
    fn with_here() -> Value {
        let mut m = fake_models();
        for (id, st) in [("gemma4-e4b", "missing"), ("qwen3.6-27b", "missing"), ("nomic-embed-text", "installed")] {
            let x = m["models"].as_array_mut().unwrap().iter_mut().find(|x| x["id"] == id).unwrap();
            x["status"] = json!({ "state": st, "located": if st == "installed" { json!({ "gguf": "/m/x.gguf" }) } else { json!({}) } });
        }
        m["engines"][1]["installed"] = json!(true);
        m["extras"] = json!([
            { "path": "/m/found/Small-3B-Q4.gguf", "name": "Small-3B-Q4.gguf", "size": 2.0e9, "kind": "chat" },
            { "path": "/m/found/Mid-14B-Q4.gguf", "name": "Mid-14B-Q4.gguf", "size": 9.0e9, "kind": "chat" },
            { "path": "/m/found/Big-70B-Q4.gguf", "name": "Big-70B-Q4.gguf", "size": 40.0e9, "kind": "chat" },
            { "path": "/m/found/mmproj-x.gguf", "name": "mmproj-x.gguf", "size": 9.0e8, "kind": "chat" },
            { "path": "/m/found/Two-00002-of-00002.gguf", "name": "Two-00002-of-00002.gguf", "size": 9.0e9, "kind": "chat" }
        ]);
        m
    }

    fn mid() -> Setup {
        let mut s = Setup::default();
        apply_hardware(&mut s, &json!({ "gpu": { "name": "NVIDIA GeForce RTX 5070 Ti", "vramGB": 16 }, "vramGB": 16, "ramGB": 32 }));
        s
    }

    #[test]
    fn models_on_the_computer_come_first_and_cost_nothing() {
        let mut s = mid();
        assert_eq!(s.hw.gpu, "NVIDIA GeForce RTX 5070 Ti", "the card's name is inside the gpu object");
        // The pack's main model is here: it is the default and nothing is downloaded.
        let mut m = with_here();
        m["models"][0]["status"] = json!({ "state": "installed", "located": { "gguf": "/m/g.gguf" } });
        let plan = apply_models(&mut s, &m, "mid");
        assert_eq!((s.model_id.as_str(), s.total_gb()), ("gemma4-e4b", 0.0));
        let calls = finish_calls(&s, &plan, &m, "");
        let dl = &calls.iter().find(|c| c.0 == "/api/models/download").unwrap().1;
        assert_eq!(dl["ids"], json!(["gemma4-e4b", "nomic-embed-text"]), "both end at once and fill their slots");
        // Only its picture reader is missing: only that is counted.
        m["models"][0]["status"] = json!({ "state": "partial", "located": { "gguf": "/m/g.gguf" } });
        m["left"] = json!({ "gemma4-e4b": 0.5 });
        apply_models(&mut s, &m, "mid");
        assert_eq!((s.model_id.as_str(), s.total_gb()), ("gemma4-e4b", 0.5));
    }

    #[test]
    fn a_file_the_catalog_does_not_know_can_be_the_default() {
        let (mut s, m) = (mid(), with_here());
        let plan = apply_models(&mut s, &m, "mid");
        assert_eq!(s.model, "Mid-14B-Q4", "the largest that fits");
        assert_eq!(s.here, vec!["file:/m/found/Mid-14B-Q4.gguf", "file:/m/found/Small-3B-Q4.gguf", "file:/m/found/Big-70B-Q4.gguf"]);
        assert_eq!(s.total_gb(), 0.0);
        let mut sent = Vec::new();
        run(finish_calls(&s, &plan, &m, ""), |_, r, b, _| {
            sent.push((r.to_string(), b.cloned().unwrap_or(Value::Null)));
            Ok((200, if r == "/api/own-models" { json!({ "added": { "id": "own-mid-14b" } }) } else { json!({}) }))
        }).unwrap();
        assert!(sent.contains(&("/api/own-models".into(), json!({ "gguf": "/m/found/Mid-14B-Q4.gguf", "name": "Mid-14B-Q4" }))));
        assert!(sent.contains(&("/api/models/role".into(), json!({ "job": "bob", "value": "own-mid-14b" }))));
        assert!(!sent.iter().any(|(r, b)| r == "/api/models/download" && b["ids"].to_string().contains("engine:brainengine")), "the engine is here");
        // Added already by a first try: its id is looked up.
        let mut role = Value::Null;
        run(finish_calls(&s, &plan, &m, ""), |how, r, b, _| {
            if r == "/api/models/role" { role = b.unwrap()["value"].clone(); }
            Ok(match (how, r) { ("GET", _) => (200, json!({ "models": [{ "id": "own-x", "ownFile": "/m/found/Mid-14B-Q4.gguf" }] })), (_, "/api/own-models") => (400, json!({ "error": "That file is already on the list." })), _ => (200, json!({})) })
        }).unwrap();
        assert_eq!(role, "own-x");
        // Your own pick stays when the list is read again.
        s.choose("qwen3.5-9b"); s.picked = true;
        apply_models(&mut s, &m, "mid");
        assert_eq!(s.model_id, "qwen3.5-9b");
    }

    /// Every model on the PC is in the list, the ones too large for the card too: a split Qwen 4 the catalog knows,
    /// another build of it that it doesn't, and one that sees pictures.
    #[test]
    fn every_model_on_the_computer_is_listed_whatever_its_size() {
        let (mut s, mut m) = (mid(), with_here());
        m["models"].as_array_mut().unwrap().push(json!({ "id": "qwen4-35b-a3b", "name": "Qwen 4 35B-A3B", "category": "coding", "jobs": ["tinker", "bob"], "sizeGB": 37.1, "vramGB": 16,
            "status": { "state": "installed", "located": { "gguf": "/m/a-00001-of-00002.gguf", "gguf-part-2": "/m/a-00002-of-00002.gguf" } } }));
        for (n, kind) in [("Qwen4-35B-A3B-Mine-IQ2_S-00001-of-00002.gguf", "chat"), ("Qwen4-VL-Q4.gguf", "vision")] {
            m["extras"].as_array_mut().unwrap().push(json!({ "path": format!("/m/{n}"), "name": n, "size": 24.0e9, "kind": kind }));
        }
        apply_models(&mut s, &m, "mid");
        for id in ["qwen4-35b-a3b", "file:/m/Qwen4-35B-A3B-Mine-IQ2_S-00001-of-00002.gguf", "file:/m/Qwen4-VL-Q4.gguf"] {
            assert!(s.here.iter().any(|h| h == id), "{id}: {:?}", s.here);
            assert_eq!(s.choices.iter().find(|c| c.0 == id).unwrap().2, 0.0, "{id} is marked as on this computer");
        }
    }

    #[test]
    fn a_newer_generation_that_is_here_is_picked_over_the_recommended_one() {
        assert_eq!(generation("Qwen3.6 35B-A3B"), Some(("qwen".into(), 3.6, 35.0)));
        assert_eq!(generation("Qwen4-35B-A3B-Mine-IQ2_S-00001-of-00002"), Some(("qwen".into(), 4.0, 35.0)));
        assert_eq!((generation("Mid-14B-Q4"), generation("Gemma 4 E4B")), (None, None));
        let has = |id: &str, name: &str, gb: f32, state: &str| json!({ "id": id, "name": name, "category": "chat", "jobs": ["bob"], "sizeGB": gb, "vramGB": 16,
            "status": { "state": state, "located": { "gguf": "/m/x.gguf" } } });
        let picked = |more: Vec<Value>| {
            let (mut s, mut m) = (mid(), fake_models());
            m["packs"][0]["slots"] = json!({ "old": ["bob"] });
            let list = m["models"].as_array_mut().unwrap();
            list.push(has("old", "Qwen3.6 35B-A3B", 23.3, "installed"));
            list.extend(more);
            apply_models(&mut s, &m, "mid");
            s.model_id
        };
        assert_eq!(picked(vec![]), "old");
        assert_eq!(picked(vec![has("cut", "Qwen 4 35B-A3B Abliterated GSQ-RCO", 37.3, "installed"), has("new", "Qwen 4 35B-A3B", 37.1, "installed")]), "new");
        // A half-downloaded one, a much smaller one, and one too large for this computer leave the recommended one.
        assert_eq!(picked(vec![has("new", "Qwen 4 35B-A3B", 37.1, "partial")]), "old");
        assert_eq!(picked(vec![has("tiny", "Qwen 4 4B", 3.0, "installed")]), "old");
        let mut large = has("large", "Qwen 4 397B-A17B", 200.0, "installed");
        large["vramGB"] = json!(200);
        assert_eq!(picked(vec![large]), "old");
    }

    #[test]
    fn skipping_downloads_nothing() {
        let mut s = mid();
        let plan = apply_models(&mut s, &fake_models(), "mid");
        s.skipped = true;
        s.folder = "/elsewhere".into();
        assert_eq!(finish_calls(&s, &plan, &fake_models(), "/home/x"), vec![("/api/settings", json!({ "setupDone": true }), "")]);
        apply_models(&mut s, &with_here(), "mid");
        let calls = finish_calls(&s, &plan, &with_here(), "");
        assert_eq!(calls.iter().map(|c| c.0).collect::<Vec<_>>(), vec!["/api/own-models", "/api/models/role", "/api/settings"], "a model that is here is used");
    }
}
