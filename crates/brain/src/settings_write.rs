// Group "settings-writes": POST /api/settings (src/server.js), what the Settings window and the first-run screens send.
//
// A cut-over group: Node keeps its settings in memory, so this answers only once Node no longer runs. Each key the
// request carries is handled in Node's order, saved as Node saves it (config::Settings: saveSettings merges, and
// replaceSettings saves whole), and answered with the same field Node puts in its reply. A field Node reads back from
// its own view of the settings is taken from settings::view after the last change, which gives the same value.
//
// Keys whose change does more than save do that too, as Node does it: files made or deleted (quick notes, the tool
// record, what the tools learned, the document index, the workshop's README, the card Bob saw last), the Save folder
// checked, the session switched on the chat desk, the brain list checked on GitHub through `Outside`. What only a
// running part of Node does (the housekeeper's background work, the engine's memory modes, the battery look, the
// sandbox probe, the engine keeper's check) is listed in PORT.md. What Node then hands to its window (tray, icon, own
// bar, style, the tray dot, start-up with the computer) is the Lightsmith shell's.
//
// While "Settings undo (last 20)" is on, every change is recorded by config::Settings (settings_undo.rs).

use crate::config::{self, clean_chat_heads, clean_housekeeping, clean_job_helps, clean_text_size, Settings, READING_PICKS, TURBO_MEMS};
use crate::js::{self, get, is_obj, is_true};
use crate::{brains, settings, Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::sync::OnceLock;

/// tuning.js TUNING_KEYS.
const TUNING_KEYS: &[&str] = &["readyWhileTyping", "gamesFirst", "pictureFit"];
/// everyday.js EVERYDAY_SWITCHES.
const EVERYDAY_SWITCHES: &[&str] = &["readableFont", "profilesOn", "todayCard", "focusTimer", "receipts", "updateTour", "trayDot"];
const GAMING_CARD: &[&str] = &["auto", "never", "always"];
const SPEED_KEYS: &[&str] = &["threads", "batch", "ubatch", "ctx", "draft", "modelArgs", "args", "fit", "turbo", "brainEngine", "expertsPerWord"];
/// Plain switches saved as given and answered as the settings view shows them, in Node's order within each list.
const SWITCHES_A: &[&str] = &["oneBrain", "allTools"];
const SWITCHES_B: &[&str] = &["resumeJobs", "planFirst", "pictureNoWait"];
const SWITCHES_C: &[&str] = &["webSearch"];
const SWITCHES_D: &[&str] = &["quantPicker", "naughtyList"];
const SWITCHES_E: &[&str] = &["labPro", "labLessons"];
const SWITCHES_F: &[&str] = &["talkOver", "readDocs", "netVoices", "carryIn", "phoneGlance", "netOverlay", "netFiles"];
const SWITCHES_G: &[&str] = &["howtos", "editOwn"];
const SWITCHES_H: &[&str] = &["turboExperts", "turboStandins", "turboDriveStandins", "turboKeepGuesses", "turboSink"];
const SWITCHES_I: &[&str] = &["stopWords", "answerMidJob", "quickSeesJob", "chatRedo"];
const SWITCHES_J: &[&str] = &["guppiNotes", "patchesSteps", "statusJokes", "thinkBubble", "toolHelp"];
const SWITCHES_K: &[&str] = &["toolSets", "soloEffort"];
const SWITCHES_L: &[&str] = &["readFirst", "stepThinking", "toolLearning"];
const SWITCHES_M: &[&str] = &["memorySources", "memoryExpiry", "memoryWhere", "docPlaces", "weeklyDigest"];
const SWITCHES_N: &[&str] = &["chatFiles", "mathView", "shortcuts", "promptMenu", "docView"];

fn is_str(b: &Value, k: &str) -> bool {
    matches!(get(b, k), Some(Value::String(_)))
}
/// `b[k] && typeof b[k] === 'object'` (arrays too).
fn js_obj(b: &Value, k: &str) -> bool {
    matches!(get(b, k), Some(Value::Object(_) | Value::Array(_)))
}
fn has(b: &Value, k: &str) -> bool {
    get(b, k).is_some()
}

/// server.js LOOK_ID_RE.
fn look_id_ok(s: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^(?:[a-z]{1,20}(?:-[0-9]{1,2})?|c:[a-z0-9.]{1,80})$").unwrap()).is_match(s)
}

/// privacy-services.js privacyGate for /api/settings: turning on web search or a cloud helper shows its privacy card
/// first (428), until the page sends the change again with x-bob-privacy-ok naming it. Node asks this before anything
/// else, even before the "only on this computer" check.
pub(crate) fn privacy_gate(b: &Value, cfg: &Value, ok_header: &str) -> Option<Reply> {
    let ok: Vec<&str> = ok_header.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    let mut need: Vec<&str> = Vec::new();
    if is_true(get(b, "webSearch")) && !is_true(get(cfg, "webSearch")) {
        need.push("web-search");
    }
    if let Some(Value::Object(helpers)) = get(b, "cloudHelpers") {
        let on_now = |id: &str| is_true(js::at(cfg, &["cloudHelpers", id, "enabled"]));
        if helpers.iter().any(|(id, v)| is_true(get(v, "enabled")) && !on_now(id)) {
            need.push("cloud-helpers");
        }
    }
    if crate::cloud_brains::turning_on(b, cfg) {
        need.push(crate::cloud_brains::PRIVACY_ID);
    }
    if crate::chat_heads::turning_on(b, cfg) {
        need.push(crate::chat_heads::PRIVACY_ID);
    }
    privacy_stop(need, &ok)
}

/// The rest of privacyGate: the services still to confirm, each with its privacy card (428), or None to go ahead.
pub(crate) fn privacy_stop(mut need: Vec<&str>, ok: &[&str]) -> Option<Reply> {
    need.retain(|id| !ok.contains(id));
    if need.is_empty() {
        return None;
    }
    let cards: Vec<Value> = need.iter().map(|id| {
        let mut card = Map::new();
        card.insert("id".into(), json!(id));
        if *id == crate::cloud_brains::PRIVACY_ID {
            card.extend(js::spread(Some(&crate::cloud_brains::privacy_card())));
        } else if *id == crate::chat_heads::PRIVACY_ID {
            card.extend(js::spread(Some(&crate::chat_heads::privacy_card())));
        } else {
            card.extend(js::spread(js::at(config::tables(), &["privacyServices", id])));
        }
        Value::Object(card)
    }).collect();
    Some(Reply::json(428, json!({
        "error": "This sends data out of this replicant matrix. Confirm it on the privacy card first.",
        "ok": false,
        "why": "This sends data out. Turn it on at the replicant matrix itself (Settings), where its privacy card shows what it sends and where.",
        "privacy": cards
    })))
}

/// POST /api/settings.
pub fn post(brain: &Brain, c: &Call) -> Reply {
    let body = c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}));
    let mut s = Settings::open(&brain.home, &brain.machine);
    if let Some(stop) = privacy_gate(&body, &s.cfg, &c.privacy_ok) {
        return stop;
    }
    if !c.local {
        return Reply::err(403, "Downloads and settings can only be changed on this replicant matrix itself.");
    }
    // Every settings change goes in the logbook with its keys, so nothing changes without a trace.
    let keys: Vec<&str> = body.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
    let engine = body.get("engine").filter(|v| js::truthy(Some(v))).map(|v| format!(" (engine -> {})", js::string(Some(v)))).unwrap_or_default();
    crate::logbook::log(&s.cfg, "settings", &format!("changed: {}{engine}", keys.join(", ")));
    match change(&mut s, &body, brain) {
        Ok(out) => Reply::ok(Value::Object(out)),
        Err(e) => Reply::err(409, &e.to_string()),
    }
}

/// What the reply takes from the settings view once every change is made.
enum Out {
    Value(Value),
    View,
}

fn change(s: &mut Settings, b: &Value, brain: &Brain) -> std::io::Result<Map<String, Value>> {
    let m = &brain.machine;
    let mut out: Vec<(String, Out)> = Vec::new();
    let put = |out: &mut Vec<(String, Out)>, k: &str, v: Out| {
        if let Some(i) = out.iter().position(|(x, _)| x == k) {
            out[i].1 = v;
        } else {
            out.push((k.to_string(), v));
        }
    };
    let cfg_or = |s: &Settings, k: &str, d: Value| get(&s.cfg, k).filter(|v| js::truthy(Some(v))).cloned().unwrap_or(d);
    macro_rules! switches {
        ($list:expr) => {
            for k in $list {
                if let Some(Value::Bool(v)) = get(b, k) {
                    s.save(&json!({ *k: v }))?;
                    put(&mut out, k, Out::View);
                }
            }
        };
    }

    if has(b, "autostart") {
        set_autostart(s, m, is_true(get(b, "autostart")))?;
        put(&mut out, "autostart", Out::View);
    }
    switches!(&["useOllama"]);
    if has(b, "setupDone") {
        s.save(&json!({ "setupDone": is_true(get(b, "setupDone")) }))?;
        put(&mut out, "setupDone", Out::Value(get(&s.cfg, "setupDone").cloned().unwrap_or(Value::Null)));
    }
    if has(b, "wantsAsked") {
        s.save(&json!({ "wantsAsked": is_true(get(b, "wantsAsked")) }))?;
        put(&mut out, "wantsAsked", Out::View);
    }
    // Review on another computer (review-server.js): { url, model, name }, cleaned, or null to review here.
    if has(b, "reviewServer") {
        let v = crate::config::clean_review_server(get(b, "reviewServer"));
        s.save(&json!({ "reviewServer": v }))?;
        put(&mut out, "reviewServer", Out::Value(crate::config::clean_review_server(get(&s.cfg, "reviewServer"))));
    }
    // Cloud brains (cloud_brains.rs): Lightsmith's own switch. Turned off while a cloud brain is the main brain, the
    // chat says why at the next turn rather than switching brains for you.
    switches!(&[crate::cloud_brains::SWITCH]);
    // Look up knowledge (knowledge.rs, library.rs): Lightsmith's own switch. Remember what it looks up (looked_up.rs) too.
    switches!(&[crate::knowledge::SWITCH, crate::looked_up::SWITCH]);
    // Search by meaning (library_embed.rs): the embedding model; blank turns it off.
    if is_str(b, crate::library_embed::SETTING) {
        s.save(&json!({ crate::library_embed::SETTING: b[crate::library_embed::SETTING] }))?;
        put(&mut out, crate::library_embed::SETTING, Out::View);
    }
    if js_obj(b, "cloudHelpers") {
        s.save(&json!({ "cloudHelpers": b["cloudHelpers"] }))?;
        put(&mut out, "cloud", Out::Value(brains::cloud_status(&s.cfg, m)));
    }
    if let Some(look) = get(b, "look").and_then(Value::as_str).filter(|l| look_id_ok(l)) {
        let from = get(&s.cfg, "look").filter(|v| js::truthy(Some(v))).and_then(Value::as_str).unwrap_or("sysop").to_string();
        let mut patch = json!({ "look": look });
        if from != look {
            patch["lookChange"] = json!({ "from": from, "to": look, "at": js::num(js::now_ms()) });
        }
        s.save(&patch)?;
        put(&mut out, "look", Out::Value(json!(look)));
        put(&mut out, "lookText", Out::View);
    }
    if js_obj(b, "personality") {
        let mut p = js::spread(get(&s.cfg, "personality"));
        p.extend(js::spread(get(b, "personality")));
        s.save(&json!({ "personality": settings::personality(Some(&Value::Object(p))) }))?;
        put(&mut out, "personality", Out::View);
    }
    if let Some(raw) = get(b, "callMe").and_then(Value::as_str) {
        let kept: String = raw.chars().filter(|c| !matches!(*c, '\u{0}'..='\u{1f}' | '<' | '>' | '{' | '}' | '"' | '`' | '\\')).collect();
        let name = js::slice(js::trim(&js::squash_space(&kept)), 40);
        s.save(&json!({ "callMe": name }))?;
        let user = if name.is_empty() { get(&s.cfg, "windowsName").cloned().unwrap_or(Value::Null) } else { json!(name) };
        s.cfg["userName"] = user.clone();
        put(&mut out, "userName", Out::Value(user));
        put(&mut out, "callMe", Out::Value(json!(name)));
    }
    if js_obj(b, "houseStyle") {
        s.replace(&json!({ "houseStyle": b["houseStyle"] }))?;
        put(&mut out, "houseStyle", Out::View);
    }
    if let Some(list @ Value::Array(_)) = get(b, "projectList") {
        let list = config::clean_projects(Some(list));
        let bad = list.iter().find(|p| !Path::new(p["path"].as_str().unwrap_or("")).is_dir());
        if let Some(bad) = bad {
            put(&mut out, "projectError", Out::Value(json!(format!("I can't find the folder {}.", bad["path"].as_str().unwrap_or("")))));
        } else {
            let def = match get(b, "defaultProject") {
                Some(Value::String(d)) => d.clone(),
                _ => get(&s.cfg, "defaultProject").and_then(Value::as_str).unwrap_or("").to_string(),
            };
            let keep = if list.iter().any(|p| p["name"] == json!(def)) { def } else { String::new() };
            s.replace(&json!({ "projectList": list, "defaultProject": keep }))?;
        }
        let projects: Vec<Value> = get(&s.cfg, "projects").and_then(Value::as_object).map(|o| o.iter().map(|(name, p)| {
            let missing = !p.as_str().is_some_and(|x| Path::new(x).exists());
            json!({ "name": name, "path": p, "missing": missing })
        }).collect()).unwrap_or_default();
        put(&mut out, "projectList", Out::Value(Value::Array(projects)));
        put(&mut out, "defaultProject", Out::View);
    }
    // 1.5.41 Save folder (Settings): a folder the user picked, or '' for Bob's own (Made by Bob).
    if let Some(raw) = get(b, "saveDir").and_then(Value::as_str) {
        let want = js::trim(raw).to_string();
        let bad = if want.is_empty() { String::new() } else { save_dir_problem(&s.cfg, &want) };
        if !bad.is_empty() {
            put(&mut out, "saveDirError", Out::Value(json!(bad)));
        } else {
            let mut used: Vec<Value> = Vec::new();
            for d in js::concat_list(get(&s.cfg, "saveDirsUsed")).into_iter().chain(get(&s.cfg, "saveDir").filter(|v| js::truthy(Some(v))).cloned()) {
                if !used.contains(&d) {
                    used.push(d);
                }
            }
            let from = used.len().saturating_sub(10);
            let dir = if want.is_empty() { String::new() } else { js::ps(&js::resolve(Path::new(&want))) };
            s.replace(&json!({ "saveDir": dir, "saveDirsUsed": used[from..] }))?;
            if let Some(o) = s.cfg.as_object_mut() {
                config::apply_save_dir(o);
            }
            crate::logbook::log(&s.cfg, "settings", &format!("saving what Bob makes in {}", js::string(get(&s.cfg, "painterDir"))));
        }
        put(&mut out, "saveDir", Out::View);
    }
    if has(b, "lookComments") {
        s.save(&json!({ "lookComments": is_true(get(b, "lookComments")) }))?;
        put(&mut out, "lookComments", Out::View);
    }
    if js_obj(b, "qwenPresets") {
        if let Some(o) = s.cfg.as_object_mut() {
            o.shift_remove("qwenPresets");
        }
        s.save(&json!({ "qwenPresets": b["qwenPresets"] }))?;
        let mine = is_true(config::clean_presets(get(&s.cfg, "qwenPresets")).get("on"));
        crate::logbook::log(&s.cfg, "settings", &format!("Qwen word settings: {}", if mine { "my own" } else { "Qwen's" }));
        put(&mut out, "qwenPresets", Out::View);
    }
    if js_obj(b, "style") {
        let mut st = js::spread(get(&s.cfg, "style"));
        st.extend(js::spread(get(b, "style")));
        s.save(&json!({ "style": st }))?;
        put(&mut out, "style", Out::Value(get(&s.cfg, "style").cloned().unwrap_or(Value::Null)));
    }
    if is_str(b, "session") {
        s.save(&json!({ "session": b["session"] }))?;
        let id = get(&s.cfg, "session").filter(|v| js::truthy(Some(v))).and_then(Value::as_str).unwrap_or("normal").to_string();
        put(&mut out, "session", Out::Value(set_session(s, brain, &id)?));
    }
    if js_obj(b, "sessionBrains") {
        s.save(&json!({ "sessionBrains": b["sessionBrains"] }))?;
        put(&mut out, "sessionBrains", Out::View);
    }
    if let Some(id) = get(b, "catalogRemove").and_then(Value::as_str) {
        let mut list = get(&s.cfg, "catalogRemoved").and_then(Value::as_array).cloned().unwrap_or_default();
        list.push(json!(id));
        s.save(&json!({ "catalogRemoved": config::clean_removed(Some(&Value::Array(list))) }))?;
        put(&mut out, "catalogRemoved", Out::Value(cfg_or(s, "catalogRemoved", json!([]))));
    }
    if let Some(id) = get(b, "catalogPutBack").and_then(Value::as_str) {
        let list: Vec<Value> = get(&s.cfg, "catalogRemoved").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().filter(|x| x.as_str() != Some(id)).collect();
        s.cfg["catalogRemoved"] = Value::Array(list.clone());
        s.save(&json!({ "catalogRemoved": list }))?;
        put(&mut out, "catalogRemoved", Out::Value(get(&s.cfg, "catalogRemoved").cloned().unwrap_or(Value::Null)));
    }
    if js_obj(b, "activeModels") {
        s.save(&json!({ "activeModels": b["activeModels"] }))?;
        put(&mut out, "activeModels", Out::View);
    }
    if js_obj(b, "tts") {
        let t = &b["tts"];
        let mut patch = Map::new();
        for (k, ok) in [("voice", t.get("voice").is_some_and(Value::is_string)), ("speed", t.get("speed").is_some_and(Value::is_number)), ("windowsVoice", t.get("windowsVoice").is_some_and(Value::is_string))] {
            if ok {
                patch.insert(k.into(), t[k].clone());
            }
        }
        s.save(&json!({ "tts": patch }))?;
        let tts = get(&s.cfg, "tts").cloned().unwrap_or(Value::Null);
        let f = |k: &str, d: Value| get(&tts, k).filter(|v| js::truthy(Some(v))).cloned().unwrap_or(d);
        let mut o = Map::new();
        o.insert("provider".into(), f("provider", json!("")));
        if let Some(v) = get(&tts, "voice") {
            o.insert("voice".into(), v.clone());
        }
        o.insert("speed".into(), f("speed", json!(1)));
        o.insert("windowsVoice".into(), f("windowsVoice", json!("")));
        put(&mut out, "tts", Out::Value(Value::Object(o)));
    }
    if js_obj(b, "speed") {
        let sp: Map<String, Value> = js::spread(get(b, "speed")).into_iter().filter(|(k, _)| SPEED_KEYS.contains(&k.as_str())).collect();
        let restart = sp.contains_key("brainEngine");
        s.save(&json!({ "llamacpp": sp }))?;
        put(&mut out, "speed", Out::View);
        if restart {
            put(&mut out, "restart", Out::Value(json!(true)));
        }
    }
    if js_obj(b, "sessionCtx") {
        s.save(&json!({ "sessionCtx": b["sessionCtx"] }))?;
        if let Some(v) = get(&s.cfg, "sessionCtx") {
            put(&mut out, "sessionCtx", Out::Value(v.clone()));
        }
    }
    switches!(&["brainCtxOn", "brainCtxStretch"]);
    if js_obj(b, "brainCtx") {
        s.save(&json!({ "brainCtx": b["brainCtx"] }))?;
        put(&mut out, "brainCtx", Out::View);
    }
    if is_obj(get(b, "brainPlace")) {
        let mut bp = js::spread(get(&s.cfg, "brainPlace"));
        bp.extend(js::spread(get(b, "brainPlace")));
        s.save(&json!({ "brainPlace": bp }))?;
        put(&mut out, "brainPlace", Out::Value(cfg_or(s, "brainPlace", json!({}))));
    }
    // "Free memory when Bob is idle" and "Unload brains after" are one setting (brain-loading.js brainMode, keepTime).
    // Node then applies the mode to its running engine (applyBrainMode); Lightsmith's engine reads it when it loads.
    if let Some(keep) = get(b, "ollamaKeepAlive").and_then(Value::as_str) {
        if keep == "-1" {
            s.save(&json!({ "brainMode": "always" }))?;
        } else {
            let mode = settings::brain_mode(&s.cfg);
            s.save(&json!({ "ollamaKeepAlive": keep, "brainMode": mode }))?;
        }
    }
    if let Some(mode) = js::str_in(get(b, "brainMode"), BRAIN_MODES) {
        let mut patch = json!({ "brainMode": mode });
        if mode == "wake" && get(&s.cfg, "ollamaKeepAlive").is_some_and(|v| js::string(Some(v)) == "-1") {
            patch["ollamaKeepAlive"] = json!("5m");
        }
        s.save(&patch)?;
    }
    if is_str(b, "ollamaKeepAlive") || is_str(b, "brainMode") {
        put(&mut out, "brainMode", Out::View);
        put(&mut out, "ollamaKeepAlive", Out::View);
    }
    switches!(SWITCHES_A);
    // memoryRecall: Node's housekeeper then fills the memory lines' vectors in the background (not in Lightsmith yet).
    if let Some(Value::Bool(v)) = get(b, "memoryRecall") {
        s.save(&json!({ "memoryRecall": v }))?;
        put(&mut out, "memoryRecall", Out::View);
        put(&mut out, "memoryBanks", Out::View);
    }
    switches!(SWITCHES_B);
    for k in TUNING_KEYS {
        if let Some(Value::Bool(v)) = get(b, k) {
            s.save(&json!({ *k: v }))?;
            put(&mut out, k, Out::View);
        }
    }
    // The idle check and the game watcher read these at every look (auto_session.rs, game_switch.rs).
    switches!(&["autoSession", "gameSwitch"]);
    switches!(SWITCHES_C);
    // Skills (skills.rs): Lightsmith's own switch.
    switches!(&[crate::skills::SWITCH]);
    if let Some(Value::Bool(v)) = get(b, "hfGated") {
        s.save(&json!({ "hfGated": v }))?;
        put(&mut out, "hfGated", Out::View);
        put(&mut out, "hfKeySaved", Out::View);
    }
    switches!(SWITCHES_D);
    if let Some(Value::Bool(v)) = get(b, "catalogUpdates") {
        s.save(&json!({ "catalogUpdates": v }))?;
        put(&mut out, "catalogUpdates", Out::View);
        if crate::catalog::updates_on(&s.cfg) {
            put(&mut out, "listCheck", Out::Value(crate::catalog::check(brain, &s.cfg)));
        }
    }
    switches!(SWITCHES_E);
    if let Some(Value::Bool(v)) = get(b, "computerLab") {
        let room = settings::lab_room(m.total_mem);
        if *v && room["ok"] != json!(true) {
            put(&mut out, "computerLabWhy", Out::Value(room["why"].clone()));
        } else {
            s.save(&json!({ "computerLab": v }))?;
        }
        put(&mut out, "computerLab", Out::View);
    }
    switches!(SWITCHES_F);
    if is_obj(get(b, "chatHeads")) {
        let mut h = js::spread(Some(&clean_chat_heads(get(&s.cfg, "chatHeads"))));
        h.extend(js::spread(get(b, "chatHeads")));
        s.save(&json!({ "chatHeads": clean_chat_heads(Some(&Value::Object(h))) }))?;
        put(&mut out, "chatHeads", Out::View);
    }
    if js_obj(b, "netVoiceMap") {
        s.save(&json!({ "netVoiceMap": b["netVoiceMap"] }))?;
        put(&mut out, "netVoiceMap", Out::View);
    }
    switches!(SWITCHES_G);
    if js::str_in(get(b, "turboMem"), TURBO_MEMS).is_some() {
        s.save(&json!({ "turboMem": b["turboMem"] }))?;
        put(&mut out, "turboMem", Out::View);
    }
    switches!(SWITCHES_H);
    if let Some(v) = get(b, "hotExpertsGB") {
        s.save(&json!({ "hotExpertsGB": v }))?;
        put(&mut out, "hotExpertsGB", Out::View);
    }
    if js::str_in(get(b, "readingSpeed"), READING_PICKS).is_some() {
        s.save(&json!({ "readingSpeed": b["readingSpeed"] }))?;
        put(&mut out, "readingSpeed", Out::View);
        put(&mut out, "readingSteps", Out::View);
    }
    for k in config::extra_switches() {
        if let Some(Value::Bool(v)) = get(b, &k) {
            s.save(&json!({ k.clone(): v }))?;
            put(&mut out, &k, Out::View);
            if k == "laptopMode" {
                // Node looks at the battery again (engine-extras-run.js laptopChanged); its answer is the view's.
                put(&mut out, "onBattery", Out::View);
            }
            if k == "newCardTest" && *v {
                new_card_check(&s.cfg, m);
            }
            if k == "engineNotes" {
                put(&mut out, "engineNote", if *v { Out::View } else { Out::Value(json!("")) });
            }
        }
    }
    if is_obj(get(b, "engineTuning")) {
        let t = merge_tuning(get(&s.cfg, "engineTuning"), &b["engineTuning"]);
        s.save(&json!({ "engineTuning": t }))?;
        put(&mut out, "engineTuning", Out::View);
    }
    if is_obj(get(b, "brainMemType")) {
        s.save(&json!({ "brainMemType": b["brainMemType"] }))?;
        put(&mut out, "brainMemType", Out::View);
    }
    if is_obj(get(b, "jobHelps")) {
        let mut h = js::spread(Some(&clean_job_helps(get(&s.cfg, "jobHelps"))));
        h.extend(js::spread(get(b, "jobHelps")));
        s.save(&json!({ "jobHelps": clean_job_helps(Some(&Value::Object(h))) }))?;
        put(&mut out, "jobHelps", Out::View);
    }
    switches!(SWITCHES_I);
    // notes.js: quick notes need their file; smart notes need quick notes, so turning them on turns those on too.
    if let Some(Value::Bool(v)) = get(b, "quickNotes") {
        s.save(&json!({ "quickNotes": v }))?;
        put(&mut out, "quickNotes", Out::View);
        if is_true(get(&s.cfg, "quickNotes")) {
            ensure_notes_file(&s.cfg);
        }
    }
    if let Some(Value::Bool(v)) = get(b, "smartNotes") {
        let mut patch = json!({ "smartNotes": v });
        if *v {
            patch["quickNotes"] = json!(true);
        }
        s.save(&patch)?;
        put(&mut out, "smartNotes", Out::View);
        put(&mut out, "quickNotes", Out::View);
        if is_true(get(&s.cfg, "quickNotes")) {
            ensure_notes_file(&s.cfg);
        }
    }
    switches!(SWITCHES_J);
    // tool-record.js: off deletes the record.
    if let Some(Value::Bool(v)) = get(b, "toolRecord") {
        s.save(&json!({ "toolRecord": v }))?;
        put(&mut out, "toolRecord", Out::View);
        if !*v {
            let _ = std::fs::remove_file(tool_record_file(&s.cfg));
        }
    }
    switches!(SWITCHES_K);
    if is_str(b, "factsFirst") {
        s.save(&json!({ "factsFirst": b["factsFirst"] }))?;
        put(&mut out, "factsFirst", Out::View);
    }
    switches!(SWITCHES_L);
    // tool-learn.js forgetLearning.
    if is_true(get(b, "toolLearningForget")) {
        let _ = std::fs::remove_file(dir_of(&s.cfg, "dataDir").join("tool-learning.json"));
        put(&mut out, "toolScores", Out::Value(json!([])));
    }
    // my-docs.js, doc-index.js: off deletes the meaning index and the words held in memory. Turned on, the
    // housekeeper builds it in the background.
    if let Some(Value::Bool(v)) = get(b, "docTools") {
        s.save(&json!({ "docTools": v }))?;
        put(&mut out, "docTools", Out::View);
        if !is_true(get(&s.cfg, "docTools")) {
            crate::agent::my_docs::clear_cache();
            crate::hk_brain::forget_doc_index(brain, &s.cfg);
        }
    }
    if let Some(Value::Bool(v)) = get(b, "docMeaning") {
        s.save(&json!({ "docMeaning": v }))?;
        put(&mut out, "docMeaning", Out::View);
        if is_true(get(&s.cfg, "docMeaning")) {
            crate::hk_brain::fill_docs_soon(brain, &s.cfg);
        } else {
            crate::hk_brain::forget_doc_index(brain, &s.cfg);
        }
    }
    switches!(SWITCHES_M);
    // docFresh and notesFolders: the housekeeper then starts or stops listening for changed documents.
    switches!(&["docFresh"]);
    if get(b, "docFresh").is_some_and(Value::is_boolean) {
        crate::hk_brain::sync_doc_watch_soon(brain, &s.cfg);
    }
    if let Some(list @ Value::Array(_)) = get(b, "notesFolders") {
        s.save(&json!({ "notesFolders": list }))?;
        put(&mut out, "notesFolders", Out::View);
        crate::hk_brain::sync_doc_watch_soon(brain, &s.cfg);
    }
    switches!(SWITCHES_N);
    if let Some(Value::Bool(v)) = get(b, "parts3d") {
        s.save(&json!({ "parts3d": v }))?;
        put(&mut out, "parts3d", Out::View);
        put(&mut out, "openscadHere", Out::View);
    }
    if let Some(Value::Bool(v)) = get(b, "model3d") {
        s.save(&json!({ "model3d": v }))?;
        put(&mut out, "model3d", Out::View);
        put(&mut out, "model3dHere", Out::View);
    }
    // Code sandbox. Node's (sandbox-code.js) switched on only where its own permission model held; Lightsmith's is the
    // run_code tool (agent/run_code.rs), which needs no check before it is on: a language that can't run there says
    // why when it is called. A deliberate difference from Bob.
    if let Some(Value::Bool(v)) = get(b, "sandboxCode") {
        s.save(&json!({ "sandboxCode": *v }))?;
        put(&mut out, "sandboxCode", Out::View);
    }
    // "Work on repositories" (self-work.js): the switch, the Long memory size, the brain and the list.
    if js_obj(b, "selfWork") {
        let mut w = js::spread(get(&s.cfg, "selfWork"));
        w.extend(js::spread(get(b, "selfWork")));
        s.save(&json!({ "selfWork": Value::Object(w) }))?;
        if let Some(o) = s.cfg.as_object_mut() {
            config::apply_code_copy(o);
        }
        put(&mut out, "selfWork", Out::View);
    }
    switches!(&["tray"]);
    // everyday.js everydaySettings: one save for all of them.
    let mut every = Map::new();
    for k in EVERYDAY_SWITCHES {
        if let Some(v @ Value::Bool(_)) = get(b, k) {
            every.insert(k.to_string(), v.clone());
        }
    }
    if has(b, "textSize") {
        every.insert("textSize".into(), clean_text_size(get(b, "textSize")));
    }
    if has(b, "todayPlace") {
        every.insert("todayPlace".into(), json!(config::clean_place(get(b, "todayPlace"))));
    }
    if let Some(t) = get(b, "tourSeen").and_then(Value::as_str) {
        every.insert("tourSeen".into(), json!(js::slice(t, 20)));
    }
    if !every.is_empty() {
        s.save(&Value::Object(every.clone()))?;
        for k in every.keys() {
            put(&mut out, k, Out::View);
        }
    }
    switches!(&["ownBar", "lookIcon"]);
    if js::str_in(get(b, "gamingCard"), GAMING_CARD).is_some() {
        s.save(&json!({ "gamingCard": b["gamingCard"] }))?;
        put(&mut out, "gamingCard", Out::View);
        put(&mut out, "gamingCardNow", Out::View);
    }
    switches!(&["mootBeside"]);
    if let Some(n) = get(b, "apuHoldbackGB").and_then(Value::as_f64).filter(|n| (0.0..=8.0).contains(n)) {
        s.save(&json!({ "apuHoldbackGB": js::num(js::round(n * 2.0) / 2.0) }))?;
        put(&mut out, "apuHoldbackGB", Out::View);
    }
    switches!(&["netReview"]);
    // chatWhileBusy and quickOnCpu: Node then runs its queue again or applies the brain mode; the desk and the engine
    // read them as they go.
    switches!(&["chatWhileBusy", "quickOnCpu"]);
    if js_obj(b, "housekeeping") {
        let cur = clean_housekeeping(js::or(get(&s.cfg, "housekeeping"), &json!({})));
        let h = &b["housekeeping"];
        let mut next = js::spread(Some(&cur));
        if has(h, "enabled") {
            next.insert("enabled".into(), json!(is_true(get(h, "enabled"))));
            next.insert("chosen".into(), json!(true));
        }
        let extra = || js::concat_list(get(&cur, "extraFolders"));
        if let Some(add) = get(h, "addFolder").and_then(Value::as_str) {
            let f = config::clean_folder(&json!(add));
            let why = if f.is_empty() { "Type the full path of a folder, like C:\\Users\\you\\Videos or /home/you/Music.".to_string() } else { folder_refusal(&s.cfg, m, &f) };
            if why.is_empty() {
                let mut l = extra();
                l.push(json!(f));
                next.insert("extraFolders".into(), Value::Array(l));
            } else {
                put(&mut out, "hkFolderError", Out::Value(json!(why)));
            }
        }
        if let Some(rm) = get(h, "removeFolder").and_then(Value::as_str) {
            next.insert("extraFolders".into(), Value::Array(extra().into_iter().filter(|x| x.as_str() != Some(rm)).collect()));
        }
        if has(h, "wakeBrain") {
            next.insert("wakeBrain".into(), json!(is_true(get(h, "wakeBrain"))));
        }
        if has(h, "embedModel") {
            next.insert("embedModel".into(), h["embedModel"].clone());
        }
        for k in config::tables()["housekeeping"].as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default() {
            if js_obj(h, &k) {
                let mut kind = js::spread(get(&cur, &k));
                kind.extend(js::spread(get(h, &k)));
                next.insert(k, Value::Object(kind));
            }
        }
        s.save(&json!({ "housekeeping": clean_housekeeping(&Value::Object(next)) }))?;
        put(&mut out, "housekeeping", Out::View);
    }
    if js_obj(b, "updates") {
        s.save(&json!({ "updates": { "autoCheck": is_true(get(&b["updates"], "autoCheck")) } }))?;
        put(&mut out, "updates", Out::Value(get(&s.cfg, "updates").cloned().unwrap_or(Value::Null)));
    }
    // engine-keeper.js: turned on, the keeper checks for newer engine builds at once (engineKeeper.tick), when it runs
    // here (group "engine-keeper"); the answer is its view, given without waiting for that check.
    if js_obj(b, "engineUpdates") {
        let was = crate::engine_keeper::keeper_on(&s.cfg);
        s.save(&json!({ "engineUpdates": { "auto": get(&b["engineUpdates"], "auto") != Some(&Value::Bool(false)) } }))?;
        match brain.engine_keeper.get() {
            Some(k) => {
                if !was && crate::engine_keeper::keeper_on(&s.cfg) {
                    crate::engine_keeper::turned_on(brain);
                }
                put(&mut out, "engineUpdates", Out::Value(k.view()));
            }
            None => put(&mut out, "engineUpdates", Out::View),
        }
    }
    // ModelShop.pumpDownloads: a second download may start now.
    if js_obj(b, "downloads") {
        let mut d = js::spread(get(&s.cfg, "downloads"));
        d.extend(js::spread(get(b, "downloads")));
        s.save(&json!({ "downloads": Value::Object(d) }))?;
        if let Some(shop) = brain.shop.get() {
            shop.pump();
        }
        put(&mut out, "downloads", Out::Value(get(&s.cfg, "downloads").cloned().unwrap_or(Value::Null)));
    }
    if is_str(b, "language") {
        s.save(&json!({ "language": b["language"] }))?;
        put(&mut out, "language", Out::View);
    }
    if is_str(b, "catName") {
        s.save(&json!({ "catName": b["catName"] }))?;
        put(&mut out, "catName", Out::View);
    }
    if js_obj(b, "workshop") {
        s.save(&json!({ "workshop": b["workshop"] }))?;
        if is_true(js::at(&s.cfg, &["workshop", "enabled"])) {
            ensure_workshop(&s.cfg);
        }
        put(&mut out, "workshop", Out::View);
    }
    if get(b, "engine").and_then(Value::as_str) == Some("llamacpp") {
        s.save(&json!({ "engine": "llamacpp" }))?;
        put(&mut out, "restart", Out::Value(json!(true)));
    }
    // engines.js brainsEngineSettings: only the one engine Bob's brains may use here (Brain Engine where it has a build,
    // else Bob's own llama.cpp); anything else is left alone.
    if let Some(pick) = get(b, "brainsEngine").and_then(Value::as_str) {
        let only = if crate::setup::brain_engine_built(m) { "brainengine" } else { "llamacpp" };
        if pick == only {
            s.save(&if only == "llamacpp" { json!({ "engine": "llamacpp" }) } else { json!({ "engine": "llamacpp", "llamacpp": { "brainEngine": true } }) })?;
            put(&mut out, "restart", Out::Value(json!(true)));
            put(&mut out, "engineChoices", Out::Value(crate::setup::engine_choices(&s.cfg, m)));
        }
    }
    // The Lab's engine: '' (same as Bob's brains), Brain Engine or llama.cpp. Used from the Lab's next job.
    if is_str(b, "labEngine") {
        s.save(&json!({ "labEngine": b["labEngine"] }))?;
        put(&mut out, "engineChoices", Out::Value(crate::setup::engine_choices(&s.cfg, m)));
    }

    // Asked of the settings as they are now (out.engineChoices is worked out once its change is made).
    let view = if out.iter().any(|(_, v)| matches!(v, Out::View)) { settings::view(&s.cfg, m) } else { Value::Null };
    Ok(out.into_iter().map(|(k, v)| {
        let v = match v {
            Out::Value(v) => v,
            Out::View => view.get(&k).cloned().unwrap_or(Value::Null),
        };
        (k, v)
    }).collect())
}

/// brain-loading.js BRAIN_MODES.
const BRAIN_MODES: &[&str] = &["always", "wake"];

fn dir_of(cfg: &Value, k: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(js::string(get(cfg, k)))
}

/// autostart.js setAutostart: the Start-up shortcut older builds made is removed either way; launching at start-up is
/// the window program's (Bob.exe's login item, the Lightsmith shell's), so without it turning it on is refused.
fn set_autostart(s: &mut Settings, m: &crate::Machine, on: bool) -> std::io::Result<()> {
    if let Some(app) = m.env("APPDATA").filter(|a| !a.is_empty()) {
        let lnk = Path::new(app).join("Microsoft").join("Windows").join("Start Menu").join("Programs").join("Startup").join("Bob.lnk");
        let _ = std::fs::remove_file(lnk);
    }
    if on {
        return Err(std::io::Error::other("Launch on start-up works when Bob runs as Bob.exe."));
    }
    s.save(&json!({ "autostart": on }))
}

/// config.js saveDirProblem: why a folder can't hold what Bob makes, or ''. Bob's own code, settings and backups stay
/// off-limits.
fn save_dir_problem(cfg: &Value, dir: &str) -> String {
    let d = config::clean_dir(Some(&json!(dir)));
    if d.is_empty() {
        return "Type the whole folder path, like D:\\Bob pictures, or use Browse… to pick it.".into();
    }
    let Ok(st) = std::fs::metadata(&d) else {
        return "Bob can't find that folder. Check the spelling, or use Browse… to pick it.".into();
    };
    if !st.is_dir() {
        return "That's a file, not a folder. Pick the folder it's in, or use Browse….".into();
    }
    let p = Path::new(&d);
    let b = d.as_bytes();
    let drive = (b.len() == 2 || (b.len() == 3 && b[2] == b'\\')) && b[0].is_ascii_alphabetic() && b[1] == b':';
    if drive || p.parent().is_none() {
        return "Pick a folder, not a whole drive.".into();
    }
    if js::concat_list(get(cfg, "ownReadOnlyRoots")).iter().any(|r| settings::is_inside(Path::new(&js::string(Some(r))), p)) {
        return "That's Bob's own program or settings folder. Pick another one.".into();
    }
    let probe = p.join(format!(".bob-write-test-{}", std::process::id()));
    if std::fs::write(&probe, "").is_err() {
        return format!("Bob isn't allowed to save in {d}. Pick a folder you can save files in.");
    }
    let _ = std::fs::remove_file(&probe);
    String::new()
}

/// brain-loading.js setSession, as a pick by hand: the Gaming lock ends (unless Gaming is picked), the chat desk saves
/// its queue and looks at what may run now, and the picker says who picked it. Node also unloads its brains when no
/// turn runs; Lightsmith's engine loads the session's brain with the next job.
fn set_session(s: &mut Settings, brain: &Brain, id: &str) -> std::io::Result<Value> {
    let sessions = config::tables()["sessions"].as_object().cloned().unwrap_or_default();
    if !sessions.contains_key(id) {
        return Err(std::io::Error::other("Unknown session."));
    }
    if id != "light" && is_true(get(&s.cfg, "gamingLock")) {
        s.save(&json!({ "gamingLock": false }))?;
        broadcast(brain, json!({ "type": "gaming-lock", "on": false }));
    }
    s.cfg["session"] = json!(id);
    crate::logbook::log(&s.cfg, "session", &format!("now {id}"));
    match brain.agent.get() {
        Some(d) => d.session_switched(),
        None => crate::agent::live::resave_queue(&brain.home.data_dir, &s.cfg, js::now_ms() as i64),
    }
    let _ = s.save(&json!({ "sessionBy": "you" }));
    let now = settings::view(&s.cfg, &brain.machine)["session"].clone();
    let picked = if get(&s.cfg, "sessionBy").and_then(Value::as_str) == Some("bob") { "bob" } else { "you" };
    broadcast(brain, json!({ "type": "session", "session": now, "by": "you", "pickedBy": picked }));
    Ok(now)
}

fn broadcast(b: &Brain, ev: Value) {
    if let Some(d) = b.agent.get() {
        d.broadcast(ev);
    }
}

/// notes.js ensureNotesFile.
fn ensure_notes_file(cfg: &Value) {
    let f = dir_of(cfg, "innDir").join("quick-notes.md");
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if !f.exists() {
        let _ = std::fs::write(&f, "# Quick notes\n\nOne note per line, oldest first. You can edit this file; keep each note on one line starting with \"- \".\n\n");
    }
}

/// tool-record.js recordFile.
fn tool_record_file(cfg: &Value) -> std::path::PathBuf {
    let dir = ["dataDir", "innDir"].iter().map(|k| js::string(get(cfg, k))).find(|d| !d.is_empty()).unwrap_or_else(|| ".".into());
    Path::new(&dir).join("tool-record.jsonl")
}

/// workshop.js ensureWorkshop: the folder, with its README the first time.
fn ensure_workshop(cfg: &Value) {
    let dir = dir_of(cfg, "innDir").join("workshop");
    let _ = std::fs::create_dir_all(&dir);
    let r = dir.join("README.txt");
    if !r.exists() {
        let _ = std::fs::write(r, WORKSHOP_README);
    }
}

const WORKSHOP_README: &str = "Bob's advanced workshop
=======================

Put ComfyUI workflows here and Bob can run them for you.

1. Build or load a workflow in ComfyUI.
2. Menu: Workflow > Export (API). Save the file into this folder.
   Give it a name that says what it does, like \"portrait with face fix.json\".
3. Ask Bob: \"use the portrait with face fix workflow for Captain Mira\".

Bob fills in the prompt (the node titled \"positive\" or \"prompt\", or the first text box), a negative prompt
(a node titled \"negative\"), reference pictures (Load Image nodes) and a new seed each time.
";

/// housekeeping.js folderRefusal: why a folder can't be added to housekeeping, or ''.
fn folder_refusal(cfg: &Value, m: &crate::Machine, f: &str) -> String {
    static SYSTEM_DIR: OnceLock<regex::Regex> = OnceLock::new();
    let system = SYSTEM_DIR.get_or_init(|| regex::Regex::new(r"(?i)^(?:[a-z]:[\\/](?:windows|program files(?: \(x86\))?|programdata)|/(?:bin|boot|dev|etc|lib|lib32|lib64|proc|run|sbin|sys|usr|var|opt|snap|system|library|applications|private))(?:[\\/]|$)").unwrap());
    let home = get(cfg, "userHome").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| m.home_dir.to_string_lossy().into_owned());
    let same = |a: &str, b: &str| js::ps(&js::resolve(Path::new(a))).to_lowercase() == js::ps(&js::resolve(Path::new(b))).to_lowercase();
    if !home.is_empty() && same(f, &home) {
        return "That is your whole home folder. Pick a folder inside it, like Downloads.".into();
    }
    for own in ["agentDir", "dataDir", "innDir"].iter().map(|k| js::string(get(cfg, k))).filter(|d| !d.is_empty()) {
        if settings::is_inside(Path::new(f), Path::new(&own)) || same(f, &own) {
            return "That folder holds Bob himself. Pick one that doesn't.".into();
        }
        if settings::is_inside(Path::new(&own), Path::new(f)) {
            return "That is one of Bob's own folders. He already looks after it.".into();
        }
    }
    if system.is_match(f) && !(!home.is_empty() && settings::is_inside(Path::new(&home), Path::new(f))) {
        return "That is a system folder. Bob leaves those alone.".into();
    }
    if !Path::new(f).is_dir() {
        return "I can't find that folder.".into();
    }
    String::new()
}

/// engine-extras-run.js cardCheck and engine-extras.js cardChange: the card Bob sees now is remembered in
/// inn/bob/card-seen.json. Node then runs a one-minute speed test on a new card once Bob is free; that test is the
/// running engine's (not in Lightsmith yet).
fn new_card_check(cfg: &Value, m: &crate::Machine) {
    let Some(g) = m.gpu.as_ref() else { return };
    let name = get(g, "name").filter(|v| js::truthy(Some(v))).map(|v| js::trim(&js::string(Some(v))).to_string());
    let Some(name) = name else { return };
    let vram = js::number(get(g, "vramGB"));
    let to = format!("{name}|{}", js::string(Some(&js::num(if vram.is_nan() { 0.0 } else { vram }))));
    let f = dir_of(cfg, "dataDir").join("card-seen.json");
    let from = js::read_json_strict(&f).map(|v| js::string(get(&v, "card"))).unwrap_or_default();
    if to != from {
        let _ = std::fs::write(&f, crate::saving::compact(&json!({ "card": to, "at": js::iso_time(js::now_ms()) })));
    }
}

/// engine-tuning.js mergeTuning: one change laid over the saved tuning, given back in its saved form.
fn merge_tuning(cur: Option<&Value>, change: &Value) -> Value {
    let mut t = config::clean_tuning(cur);
    if let Some(mode) = js::str_in(get(change, "mode"), &["bob", "hand", "conductor"]) {
        t["mode"] = json!(mode);
    }
    for k in ["fitWindow", "readerOnDemand", "liveLayers", "guessDial"] {
        if let Some(Value::Bool(on)) = get(change, k) {
            let o = t.as_object_mut().unwrap();
            if *on {
                o.insert(k.into(), json!(true));
            } else {
                o.shift_remove(k);
            }
        }
    }
    if let (Some(Value::String(model)), Some(levers @ (Value::Object(_) | Value::Array(_)))) = (get(change, "model"), get(change, "levers")) {
        if !model.is_empty() {
            let l = config::clean_levers(levers);
            let brains = t["brains"].as_object_mut().unwrap();
            if l.is_empty() {
                brains.shift_remove(model);
            } else {
                brains.insert(model.clone(), Value::Object(l));
            }
        }
    }
    config::saved_tuning(&t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_ids() {
        assert!(look_id_ok("innkeeper"));
        assert!(look_id_ok("sysop-12"));
        assert!(look_id_ok("c:abc.1"));
        assert!(!look_id_ok("Innkeeper"));
        assert!(!look_id_ok("sysop-123"));
        assert!(!look_id_ok("c:"));
    }

    #[test]
    fn privacy_cards_first() {
        let cfg = json!({ "cloudHelpers": { "a": { "enabled": true } } });
        assert!(privacy_gate(&json!({ "webSearch": false }), &cfg, "").is_none());
        assert!(privacy_gate(&json!({ "cloudHelpers": { "a": { "enabled": true } } }), &cfg, "").is_none());
        let r = privacy_gate(&json!({ "webSearch": true, "cloudHelpers": { "b": { "enabled": true } } }), &cfg, "web-search").unwrap();
        assert_eq!(r.status, 428);
        assert_eq!(r.body["privacy"].as_array().unwrap().len(), 1);
        assert_eq!(r.body["privacy"][0]["id"], "cloud-helpers");
        assert!(r.body["privacy"][0]["sends"].is_string());
        assert!(privacy_gate(&json!({ "webSearch": true }), &json!({}), " web-search , x").is_none());
        // Cloud brains (Lightsmith's own): its card comes from cloud_brains.rs, once, only when turning it on.
        let r = privacy_gate(&json!({ "cloudBrains": true }), &json!({}), "").unwrap();
        assert_eq!(r.body["privacy"][0]["id"], "cloud-brains");
        assert_eq!(r.body["privacy"][0]["name"], "Cloud brains");
        assert!(privacy_gate(&json!({ "cloudBrains": true }), &json!({}), "cloud-brains").is_none());
        assert!(privacy_gate(&json!({ "cloudBrains": false }), &json!({}), "").is_none());
        assert!(privacy_gate(&json!({ "cloudBrains": true }), &json!({ "cloudBrains": true }), "").is_none());
    }

    #[test]
    fn tuning_merge_keeps_and_drops() {
        let cur = json!({ "mode": "hand", "fitWindow": true, "list": [{ "model": "a", "ctx": 4096 }] });
        let t = merge_tuning(Some(&cur), &json!({ "fitWindow": false, "liveLayers": true, "model": "a", "levers": {} }));
        assert_eq!(t, json!({ "mode": "hand", "liveLayers": true, "list": [] }));
    }
}
