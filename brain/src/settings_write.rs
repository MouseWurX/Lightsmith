// Group "settings-writes": POST /api/settings (src/server.js), what the Settings window and the first-run screens send.
//
// A cut-over group: Node keeps its settings in memory, so this answers only once Node no longer runs. Each key the
// request carries is handled in Node's order, saved as Node saves it (config::Settings: saveSettings merges, and
// replaceSettings saves whole), and answered with the same field Node puts in its reply. A field Node reads back from
// its own view of the settings is taken from settings::view after the last change, which gives the same value.
//
// Keys whose change does more than save (start-up with the computer, the Save folder, the engine's memory modes, notes
// files, the document index, the sandbox, repositories, housekeeping, engine updates, downloads, the workshop, the
// engines, looks made on the character screen) answer 501 before anything is saved, so a request is never half done.
// What Node then hands to its window (tray, icon, own bar, style, the tray dot) is the Lightsmith shell's.

use crate::config::{self, clean_chat_heads, clean_job_helps, clean_text_size, Settings, READING_PICKS, TURBO_MEMS};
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

fn is_bool(b: &Value, k: &str) -> bool {
    matches!(get(b, k), Some(Value::Bool(_)))
}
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

/// The first key of the request this port doesn't handle yet, under the same test Node applies to it.
fn unported(b: &Value) -> Option<&'static str> {
    let list: &[(bool, &'static str)] = &[
        (has(b, "autostart"), "starting Bob with the computer (autostart)"),
        (is_str(b, "look") && get(b, "look").and_then(Value::as_str).is_some_and(|s| s.starts_with("c:") && look_id_ok(s)), "a look made on the character screen"),
        (is_str(b, "saveDir"), "the Save folder (saveDir)"),
        (is_str(b, "session"), "switching the session (session)"),
        (is_str(b, "ollamaKeepAlive") || is_str(b, "brainMode"), "when brains are unloaded (ollamaKeepAlive, brainMode)"),
        (is_bool(b, "memoryRecall"), "memory recall (memoryRecall)"),
        (is_bool(b, "pictureFit"), "pictureFit"),
        (is_bool(b, "autoSession"), "autoSession"),
        (is_bool(b, "catalogUpdates"), "catalogue updates (catalogUpdates)"),
        (is_bool(b, "laptopMode"), "laptopMode"),
        (is_true(get(b, "newCardTest")), "newCardTest"),
        (is_bool(b, "quickNotes") || is_bool(b, "smartNotes"), "quick notes (quickNotes, smartNotes)"),
        (get(b, "toolRecord") == Some(&Value::Bool(false)), "turning the tool record off (toolRecord)"),
        (is_true(get(b, "toolLearningForget")), "toolLearningForget"),
        (is_bool(b, "docTools") || is_bool(b, "docMeaning") || is_bool(b, "docFresh") || matches!(get(b, "notesFolders"), Some(Value::Array(_))), "the document switches (docTools, docMeaning, docFresh, notesFolders)"),
        (is_bool(b, "sandboxCode"), "sandboxCode"),
        (js_obj(b, "selfWork"), "Work on repositories (selfWork)"),
        (is_bool(b, "chatWhileBusy") || is_bool(b, "quickOnCpu"), "chatWhileBusy, quickOnCpu"),
        (js_obj(b, "housekeeping"), "housekeeping"),
        (js_obj(b, "engineUpdates"), "engineUpdates"),
        (js_obj(b, "downloads"), "downloads"),
        (js_obj(b, "workshop"), "workshop"),
        (is_str(b, "brainsEngine") || is_str(b, "labEngine"), "the engine choices (brainsEngine, labEngine)"),
    ];
    list.iter().find(|(hit, _)| *hit).map(|(_, why)| *why)
}

/// privacy-services.js privacyGate for /api/settings: turning on web search or a cloud helper shows its privacy card
/// first (428), until the page sends the change again with x-bob-privacy-ok naming it. Node asks this before anything
/// else, even before the "only on this computer" check.
fn privacy_gate(b: &Value, cfg: &Value, ok_header: &str) -> Option<Reply> {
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
    need.retain(|id| !ok.contains(id));
    if need.is_empty() {
        return None;
    }
    let cards: Vec<Value> = need.iter().map(|id| {
        let mut card = Map::new();
        card.insert("id".into(), json!(id));
        card.extend(js::spread(js::at(config::tables(), &["privacyServices", id])));
        Value::Object(card)
    }).collect();
    Some(Reply::with(428, json!({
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
    if let Some(why) = unported(&body) {
        return Reply::err(501, &format!("not ported yet: {why}"));
    }
    if is_true(get(&s.cfg, "settingsUndo")) {
        return Reply::err(501, "not ported yet: changing settings while Settings undo records them");
    }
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

    switches!(&["useOllama"]);
    if has(b, "setupDone") {
        s.save(&json!({ "setupDone": is_true(get(b, "setupDone")) }))?;
        put(&mut out, "setupDone", Out::Value(get(&s.cfg, "setupDone").cloned().unwrap_or(Value::Null)));
    }
    if has(b, "wantsAsked") {
        s.save(&json!({ "wantsAsked": is_true(get(b, "wantsAsked")) }))?;
        put(&mut out, "wantsAsked", Out::View);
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
    if has(b, "lookComments") {
        s.save(&json!({ "lookComments": is_true(get(b, "lookComments")) }))?;
        put(&mut out, "lookComments", Out::View);
    }
    if js_obj(b, "qwenPresets") {
        if let Some(o) = s.cfg.as_object_mut() {
            o.shift_remove("qwenPresets");
        }
        s.save(&json!({ "qwenPresets": b["qwenPresets"] }))?;
        put(&mut out, "qwenPresets", Out::View);
    }
    if js_obj(b, "style") {
        let mut st = js::spread(get(&s.cfg, "style"));
        st.extend(js::spread(get(b, "style")));
        s.save(&json!({ "style": st }))?;
        put(&mut out, "style", Out::Value(get(&s.cfg, "style").cloned().unwrap_or(Value::Null)));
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
    switches!(SWITCHES_A);
    switches!(SWITCHES_B);
    for k in TUNING_KEYS {
        if let Some(Value::Bool(v)) = get(b, k) {
            s.save(&json!({ *k: v }))?;
            put(&mut out, k, Out::View);
        }
    }
    switches!(SWITCHES_C);
    if let Some(Value::Bool(v)) = get(b, "hfGated") {
        s.save(&json!({ "hfGated": v }))?;
        put(&mut out, "hfGated", Out::View);
        put(&mut out, "hfKeySaved", Out::View);
    }
    switches!(SWITCHES_D);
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
    switches!(SWITCHES_J);
    // toolRecord: only true gets here (false deletes the record, not ported).
    switches!(&["toolRecord"]);
    switches!(SWITCHES_K);
    if is_str(b, "factsFirst") {
        s.save(&json!({ "factsFirst": b["factsFirst"] }))?;
        put(&mut out, "factsFirst", Out::View);
    }
    switches!(SWITCHES_L);
    switches!(SWITCHES_M);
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
    if js_obj(b, "updates") {
        s.save(&json!({ "updates": { "autoCheck": is_true(get(&b["updates"], "autoCheck")) } }))?;
        put(&mut out, "updates", Out::Value(get(&s.cfg, "updates").cloned().unwrap_or(Value::Null)));
    }
    if is_str(b, "language") {
        s.save(&json!({ "language": b["language"] }))?;
        put(&mut out, "language", Out::View);
    }
    if is_str(b, "catName") {
        s.save(&json!({ "catName": b["catName"] }))?;
        put(&mut out, "catName", Out::View);
    }
    if get(b, "engine").and_then(Value::as_str) == Some("llamacpp") {
        s.save(&json!({ "engine": "llamacpp" }))?;
        put(&mut out, "restart", Out::Value(json!(true)));
    }

    let view = if out.iter().any(|(_, v)| matches!(v, Out::View)) { settings::view(&s.cfg, m) } else { Value::Null };
    Ok(out.into_iter().map(|(k, v)| {
        let v = match v {
            Out::Value(v) => v,
            Out::View => view.get(&k).cloned().unwrap_or(Value::Null),
        };
        (k, v)
    }).collect())
}

/// engine-tuning.js mergeTuning: one change laid over the saved tuning, given back in its saved form.
fn merge_tuning(cur: Option<&Value>, change: &Value) -> Value {
    let mut t = config::clean_tuning(cur);
    if let Some(mode) = js::str_in(get(change, "mode"), &["bob", "hand", "conductor"]) {
        t["mode"] = json!(mode);
    }
    for k in ["fitWindow", "readerOnDemand", "liveLayers"] {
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
    fn unported_keys_answer_before_saving() {
        assert!(unported(&json!({ "autostart": false })).is_some());
        assert!(unported(&json!({ "look": "c:me" })).is_some());
        assert!(unported(&json!({ "look": "innkeeper", "toolRecord": true })).is_none());
        assert!(unported(&json!({ "toolRecord": false })).is_some());
        assert!(unported(&json!({ "notesFolders": {} })).is_none());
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
    }

    #[test]
    fn tuning_merge_keeps_and_drops() {
        let cur = json!({ "mode": "hand", "fitWindow": true, "list": [{ "model": "a", "ctx": 4096 }] });
        let t = merge_tuning(Some(&cur), &json!({ "fitWindow": false, "liveLayers": true, "model": "a", "levers": {} }));
        assert_eq!(t, json!({ "mode": "hand", "liveLayers": true, "list": [] }));
    }
}
