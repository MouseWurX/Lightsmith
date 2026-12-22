// Group "settings": GET /api/settings (src/server.js), what the Settings window reads.
//
// Built from cfg (config.rs, Node's loadConfig) and the same small files Node reads for it. The fields that come from
// Node's running state (its window, the engine, the battery, other Bobs, the document index, a running focus timer,
// a profile that is open) are given as Node gives them while idle with nothing running; PORT.md lists them under
// "Runtime fields". Everything about the computer itself comes from the brain's `Machine`.

use crate::config::{self, clean_chat_heads, clean_hands, clean_house_style, clean_housekeeping, clean_job_helps, clean_notes_folders, clean_presets, clean_text_size, clean_tuning, tables, Machine, READING_PICKS, TURBO_MEMS};
use crate::js::{self, at, get, is_true, not_false, num, number, or, ps, string, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// GET /api/settings.
pub fn handle(brain: &Brain, _call: &Call) -> Reply {
    let mut v = view(&brain.cfg(), &brain.machine);
    // With the engine keeper running here, its own view (the updates waiting, its last check as it holds it).
    if let Some(k) = brain.engine_keeper.get() {
        v["engineUpdates"] = k.view();
    }
    Reply::ok(v)
}

fn b(v: bool) -> Value {
    Value::Bool(v)
}
fn s(v: impl Into<String>) -> Value {
    Value::String(v.into())
}
fn pv(p: &Path) -> Value {
    s(ps(p))
}
/// `cfg.k || dflt`.
fn or_v(cfg: &Value, k: &str, dflt: Value) -> Value {
    let v = get(cfg, k);
    if truthy(v) {
        v.unwrap().clone()
    } else {
        dflt
    }
}
fn dir_of(cfg: &Value, k: &str) -> PathBuf {
    PathBuf::from(get(cfg, k).and_then(Value::as_str).unwrap_or(""))
}

/// The whole answer, in Node's key order.
pub fn view(cfg: &Value, m: &Machine) -> Value {
    let t = tables();
    let mut o = Map::new();
    let mut put = |k: &str, v: Value| {
        o.insert(k.to_string(), v);
    };
    let on = |k: &str| b(is_true(get(cfg, k)));
    let not_off = |k: &str| b(not_false(get(cfg, k)));
    put("useOllama", on("useOllama"));
    put("timeZone", or_v(cfg, "timeZone", s("")));
    put("timeZoneSet", on("timeZoneSet"));
    put("jobHelps", clean_job_helps(get(cfg, "jobHelps")));
    put("apuHoldbackGB", {
        let v = number(get(cfg, "apuHoldbackGB"));
        if v.is_finite() && (0.0..=8.0).contains(&v) {
            num(v)
        } else {
            json!(0.5)
        }
    });
    put("lockSecrets", not_off("lockSecrets"));
    put("autostart", b(autostart_on(m)));
    put("tray", not_off("tray"));
    put("lookIcon", on("lookIcon"));
    put("ownBar", not_off("ownBar"));
    put("ownBarNow", b(false));
    put("chatHeads", clean_chat_heads(get(cfg, "chatHeads")));
    put("netFiles", on("netFiles"));
    put("catalogUpdates", not_off("catalogUpdates"));
    put("hfGated", on("hfGated"));
    put("hfKeySaved", b(config::key_saved(cfg, m, "HF_TOKEN")));
    let lab = not_false(get(cfg, "computerLab"));
    put("computerLab", b(lab));
    put("labSaveQuestions", b(lab && is_true(at(cfg, &["labExtras", "saveQuestions"]))));
    put("computerLabRoom", lab_room(m.total_mem));
    put("qwenPresets", clean_presets(get(cfg, "qwenPresets")));
    put("qwenDefaults", t["qwenDefaults"].clone());
    put("trayHere", b(false));
    put("setupDone", b(truthy(get(cfg, "setupDone"))));
    put("wantsAsked", on("wantsAsked"));
    put("look", or_v(cfg, "look", Value::Null));
    put("lookText", s(look_text(get(cfg, "look"))));
    put("personality", personality(get(cfg, "personality")));
    put("lookComments", on("lookComments"));
    put("userName", or_v(cfg, "userName", s("")));
    put("callMe", or_v(cfg, "callMe", s("")));
    put("windowsName", or_v(cfg, "windowsName", s("")));
    if let Some(e) = get(cfg, "engine") {
        put("engine", e.clone());
    }
    put("workshop", workshop_view(cfg));
    put("catName", or_v(cfg, "catName", s("Patches")));
    put("language", s(js::str_in(get(cfg, "language"), &["en", "fr", "es"]).unwrap_or("en")));
    put("version", t["version"].clone());
    put("oneBrain", on("oneBrain"));
    put("allTools", on("allTools"));
    put("memoryRecall", on("memoryRecall"));
    put("memoryBanks", memory_banks_view(cfg));
    put("resumeJobs", on("resumeJobs"));
    put("planFirst", on("planFirst"));
    put("autoSession", not_off("autoSession"));
    put("gamingLock", on("gamingLock"));
    put("gameSwitch", not_off("gameSwitch"));
    put("sessionBy", s(if get(cfg, "sessionBy").and_then(Value::as_str) == Some("bob") { "bob" } else { "you" }));
    put("quickOnCpu", on("quickOnCpu"));
    put("chatWhileBusy", not_off("chatWhileBusy"));
    // Learn how-tos: on unless switched off (agent/howtos.rs; Bob's is off unless switched on).
    put("howtos", not_off("howtos"));
    for k in ["mootBeside", "netReview", "webSearch", "naughtyList", "quantPicker", "quickNotes"] {
        put(k, on(k));
    }
    // On by default in Lightsmith (agent/quick.rs): Edit his own messages and Quick brain sees the job.
    for k in ["editOwn", "quickSeesJob"] {
        put(k, not_off(k));
    }
    for k in config::extra_switches() {
        put(&k, on(&k));
    }
    put(crate::cloud_brains::SWITCH, on(crate::cloud_brains::SWITCH));
    put(crate::knowledge::SWITCH, on(crate::knowledge::SWITCH));
    put(crate::skills::SWITCH, on(crate::skills::SWITCH));
    put(crate::library_embed::SETTING, or_v(cfg, crate::library_embed::SETTING, s("")));
    let pick = reading_pick(cfg);
    put("readingSpeed", s(pick));
    put("readingSteps", json!(reading_steps(cfg, pick)));
    put("readingWhy", s(""));
    put("hotExpertsGB", js::nullish(get(cfg, "hotExpertsGB"), &Value::Null).clone());
    put("turboMem", s(js::str_in(get(cfg, "turboMem"), TURBO_MEMS).unwrap_or("small")));
    put("turboExperts", not_off("turboExperts"));
    for k in ["turboStandins", "turboDriveStandins", "turboKeepGuesses", "turboSink"] {
        put(k, on(k));
    }
    put("brainMemType", or_v(cfg, "brainMemType", json!({})));
    put("engineTuning", clean_tuning(get(cfg, "engineTuning")));
    put("tuningFields", t["tuningFields"].clone());
    put("onBattery", Value::Null);
    put("engineNote", s(if is_true(get(cfg, "engineNotes")) { engine_note(cfg) } else { String::new() }));
    put("docMeaning", on("docMeaning"));
    put("docIndex", Value::Null);
    put("chatPresets", on("chatPresets"));
    put("chatRedo", not_off("chatRedo"));
    for k in ["docView", "parts3d"] {
        put(k, on(k));
    }
    put("openscadHere", b(find_openscad(cfg, m)));
    put("model3d", on("model3d"));
    put("model3dHere", b(model3d_ready(cfg, m)));
    for k in ["promptMenu", "mathView", "talkOver"] {
        put(k, on(k));
    }
    // talk.js talkView.
    let key_found = config::key_saved(cfg, m, "XAI_API_KEY");
    let cloud = if get(cfg, "talkCloud").and_then(Value::as_str) == Some("xai") { "xai" } else { "off" };
    put("talkWithBob", on("talkWithBob"));
    put("talkCloud", s(cloud));
    put("talkCloudVoice", s(js::str_in(get(cfg, "talkCloudVoice"), &["eve", "ara", "rex"]).unwrap_or("eve")));
    put("talkKeyFound", b(key_found));
    put("talkWay", s(if cloud == "xai" && key_found { "xai" } else { "own" }));
    put("xaiVoices", t["xaiVoices"].clone());
    for k in ["readDocs", "netVoices"] {
        put(k, on(k));
    }
    put("netVoiceMap", or_v(cfg, "netVoiceMap", json!({})));
    put("netBobs", json!([]));
    for k in ["carryIn", "phoneGlance", "netOverlay", "shortcuts", "chatFiles", "smartNotes"] {
        put(k, on(k));
    }
    let inn = dir_of(cfg, "innDir");
    let data = dir_of(cfg, "dataDir");
    put("quickNotesFile", pv(&inn.join("quick-notes.md")));
    for k in ["docTools", "sandboxCode", "toolLearning"] {
        put(k, on(k));
    }
    put("toolScores", if is_true(get(cfg, "toolLearning")) { Value::Array(scorecard(&data).into_iter().take(12).collect()) } else { json!([]) });
    let (howtos_live, howtos_shelf) = howtos(&data);
    put("howtoCount", json!(howtos_live));
    put("ownKit", own_kit(&data, howtos_live, howtos_shelf));
    put("gamingCard", s(js::str_in(get(cfg, "gamingCard"), &["auto", "never", "always"]).unwrap_or("auto")));
    put("gamingCardNow", Value::Null);
    put("pictureNoWait", not_off("pictureNoWait"));
    for k in ["readyWhileTyping", "gamesFirst", "pictureFit"] {
        put(k, on(k));
    }
    let dl = get(cfg, "downloads");
    let pieces = js::nullish(dl.and_then(|d| get(d, "pieces")), &json!(4)).clone();
    put("downloads", json!({
        "concurrent": if dl.and_then(|d| get(d, "concurrent")).and_then(Value::as_f64) == Some(2.0) { 2 } else { 1 },
        "resumeOnStart": is_true(dl.and_then(|d| get(d, "resumeOnStart"))),
        "pieces": if pieces.as_f64().is_some_and(|p| [0.0, 4.0, 8.0].contains(&p)) { pieces } else { json!(4) }
    }));
    put("updates", json!({ "autoCheck": is_true(at(cfg, &["updates", "autoCheck"])) }));
    put("engineUpdates", engine_updates(cfg));
    put("ollamaKeepAlive", s(keep_time(cfg)));
    put("brainMode", s(brain_mode(cfg)));
    let tts = get(cfg, "tts");
    let tf = |k: &str, d: Value| {
        let v = tts.and_then(|x| get(x, k));
        if truthy(v) {
            v.unwrap().clone()
        } else {
            d
        }
    };
    put("tts", json!({
        "provider": tf("provider", s("")),
        "voice": tf("voice", t["kokoroDefault"].clone()),
        "speed": tf("speed", json!(1)),
        "windowsVoice": tf("windowsVoice", s("")),
        "voicesFolder": pv(&inn.join("voices"))
    }));
    put("kokoroVoices", t["kokoroVoices"].clone());
    put("kokoroDefault", t["kokoroDefault"].clone());
    let sessions = t["sessions"].as_object().cloned().unwrap_or_default();
    let sid = get(cfg, "session").and_then(Value::as_str).filter(|id| sessions.contains_key(*id)).unwrap_or("normal");
    put("session", with_id(sid, &sessions[sid], false));
    put("sessions", Value::Array(sessions.iter().map(|(id, x)| with_id(id, x, m.os() == "mac")).collect()));
    put("sessionBrains", session_brains(cfg));
    put("activeModels", or_v(cfg, "activeModels", json!({})));
    put("sessionCtx", or_v(cfg, "sessionCtx", json!({})));
    put("brainCtxOn", on("brainCtxOn"));
    put("brainCtxStretch", on("brainCtxStretch"));
    put("brainCtx", or_v(cfg, "brainCtx", json!({})));
    put("speed", speed_view(cfg, m));
    put("style", or_v(cfg, "style", json!({})));
    put("painter", {
        let e = at(cfg, &["painter", "engine"]);
        if truthy(e) {
            e.unwrap().clone()
        } else {
            s("comfy")
        }
    });
    put("platform", s(m.platform.clone()));
    put("os", s(m.os()));
    put("features", features(m.os()));
    put("home", get(cfg, "agentDir").cloned().unwrap_or(Value::Null));
    put("housekeeping", clean_housekeeping(js::or(get(cfg, "housekeeping"), &json!({}))));
    put("hands", clean_hands(js::or(get(cfg, "hands"), &json!({}))));
    put("houseStyle", clean_house_style(get(cfg, "houseStyle")));
    put("projectList", project_list(cfg));
    put("selfWork", self_work_view(cfg));
    put("defaultProject", or_v(cfg, "defaultProject", s("")));
    put("saveDir", json!({
        "folder": get(cfg, "painterDir").cloned().unwrap_or(Value::Null),
        "own": get(cfg, "defaultPainterDir").cloned().unwrap_or(Value::Null),
        "picked": or_v(cfg, "saveDir", s("")),
        "custom": truthy(get(cfg, "saveDir")) && !truthy(get(cfg, "saveDirMissing")),
        "missing": is_true(get(cfg, "saveDirMissing"))
    }));
    for k in ["toolHelp", "toolSets", "stepThinking"] {
        put(k, not_off(k));
    }
    put("soloEffort", on("soloEffort"));
    put("factsFirst", s(js::str_in(get(cfg, "factsFirst"), &["high", "all", "off"]).unwrap_or("off")));
    put("readFirst", on("readFirst"));
    // effort-speed.js: its table is empty in this Bob, so there is never a speed to show.
    put("effortSpeed", Value::Null);
    for k in ["toolRecord", "thinkBubble", "statusJokes", "patchesSteps", "guppiNotes"] {
        put(k, not_off(k));
    }
    put("passcodeLock", lock_view(cfg));
    // everyday.js everydayView.
    put("textSize", clean_text_size(Some(js::nullish(get(cfg, "textSize"), &json!(100)))));
    put("readableFont", on("readableFont"));
    put("profilesOn", on("profilesOn"));
    put("todayCard", on("todayCard"));
    put("todayPlace", s(config::clean_place(get(cfg, "todayPlace"))));
    put("focusTimer", on("focusTimer"));
    put("receipts", on("receipts"));
    put("updateTour", on("updateTour"));
    put("tourSeen", s(get(cfg, "tourSeen").and_then(Value::as_str).unwrap_or("")));
    put("trayDot", on("trayDot"));
    put("focusNow", json!({ "on": false }));
    put("profiles", profiles_view(cfg));
    for k in ["memorySources", "memoryExpiry", "memoryWhere", "docFresh", "docPlaces"] {
        put(k, on(k));
    }
    put("notesFolders", Value::Array(clean_notes_folders(get(cfg, "notesFolders")).into_iter().map(|mut n| {
        let p = PathBuf::from(n["path"].as_str().unwrap_or(""));
        let vault = n["kind"] == "obsidian" && p.join(".obsidian").exists();
        n["missing"] = b(!p.exists());
        n["vault"] = b(vault);
        n
    }).collect()));
    put("weeklyDigest", on("weeklyDigest"));
    put("answerMidJob", not_off("answerMidJob"));
    put("stopWords", not_off("stopWords"));
    put("labPro", on("labPro"));
    put("labLessons", on("labLessons"));
    put("reviewServer", crate::config::clean_review_server(get(cfg, "reviewServer")));
    let mut v = Value::Object(o);
    js::normalize(&mut v);
    v
}

/// autostart.js autostartOn, outside the desktop app: the old Start-up folder shortcut.
fn autostart_on(m: &Machine) -> bool {
    m.env("APPDATA").filter(|a| !a.is_empty()).is_some_and(|a| Path::new(a).join("Microsoft").join("Windows").join("Start Menu").join("Programs").join("Startup").join("Bob.lnk").exists())
}

/// lab-measure.js labRoom.
pub(crate) fn lab_room(total: Option<u64>) -> Value {
    let gb = total.unwrap_or(0) as f64 / 1024f64.powi(3);
    if gb < 12.0 {
        json!({ "ok": false, "why": format!("This replicant matrix has {} GB of memory, and the Lab needs at least 12 GB. Start Lab jobs from another Bob on your Bob-Net instead.", js::num_text(js::round(gb))) })
    } else {
        json!({ "ok": true, "why": "" })
    }
}

/// look.js lookText. Looks made on the character screen ("c:" ids) are not ported: they read as the default look.
pub(crate) fn look_text(id: Option<&Value>) -> String {
    if let Some(what) = id.and_then(Value::as_str).and_then(own_design_words) {
        return format!("\"Your own design\": {}", what.trim_end_matches('.'));
    }
    let t = &tables()["lookTexts"];
    id.and_then(Value::as_str).and_then(|i| t.get(i)).and_then(Value::as_str).unwrap_or_else(|| tables()["defaultLookText"].as_str().unwrap_or("")).to_string()
}

/// public/avatars.js decodeParts and compose's words: what a look made on the character screen ("c:" then the parts in
/// order, dotted) is, or None when the id isn't one.
pub(crate) fn own_design_words(id: &str) -> Option<String> {
    const FACE_WORDS: [&str; 8] = ["calm", "keen", "wide-eyed", "squinting", "bright", "sleepy", "fierce", "friendly"];
    const HAIR_WORDS: &[(&str, &str)] = &[("short", "short * hair"), ("buzz", "buzz-cut * hair"), ("spiky", "spiky * hair"), ("sidepart", "side-parted * hair"), ("bald", "a bald top and * sides"), ("mohawk", "a * mohawk"), ("curly", "curly * hair"), ("tied", "tied-back * hair"), ("long", "long * hair"), ("bob", "bobbed * hair"), ("ponytail", "* hair in a ponytail"), ("bun", "* hair in a bun"), ("pixie", "pixie-cut * hair"), ("curls", "curly * hair"), ("braids", "braided * hair"), ("swept", "swept * hair")];
    let av = &tables()["avatar"];
    let rest = id.strip_prefix("c:")?;
    if rest.is_empty() || rest.len() > 80 || !rest.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'.') {
        return None;
    }
    let order: Vec<&str> = av["partOrder"].as_array()?.iter().filter_map(Value::as_str).collect();
    let vals: Vec<&str> = rest.split('.').collect();
    if vals.len() != order.len() {
        return None;
    }
    let mut p = std::collections::HashMap::new();
    for (k, v) in order.iter().zip(&vals) {
        if !av["parts"][*k].as_array().is_some_and(|l| l.iter().any(|x| x.as_str() == Some(v))) {
            return None;
        }
        p.insert(*k, *v);
    }
    let n_of = |k: &str| p[k].parse::<usize>().unwrap_or(0);
    let colour = |group: &str, i: usize| {
        let list = av["colourNames"][group].as_array().cloned().unwrap_or_default();
        list.get(i % list.len().max(1)).and_then(Value::as_str).unwrap_or("").to_string()
    };
    let an = |w: &str| format!("{} {w}", if w.starts_with(|c: char| "aeiouAEIOU".contains(c)) { "an" } else { "a" });
    let cap = |s: String| {
        let mut c = s.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    };
    let face = FACE_WORDS[n_of("face") % 8];
    let body = p["body"];
    let words;
    let monsters = ["beast", "crawler", "blob", "giant"];
    if monsters.contains(&body) {
        let kind = if body == "giant" { "big humanoid" } else { body };
        words = format!("{} with {face} eyes", an(&format!("{}-coloured {kind}", colour("monster", n_of("skin")).to_lowercase())));
        if body != "giant" {
            return Some(cap(words));
        }
    } else if body == "robot" {
        words = format!("{} robot with a {face} face", an(&colour("metal", n_of("skin")).to_lowercase()));
    } else if body == "alien" {
        words = format!("{} alien with a {face} face", an(&colour("alien", n_of("skin")).to_lowercase()));
    } else {
        let hc = colour("hair", n_of("hc")).to_lowercase();
        let hair = if p["hair"] == "none" {
            "no hair".to_string()
        } else {
            let w = HAIR_WORDS.iter().find(|(k, _)| *k == p["hair"]).map(|(_, w)| w.to_string()).unwrap_or_else(|| format!("{} * hair", p["hair"])).replacen('*', &hc, 1);
            match w.strip_prefix("a ") {
                Some(r) if r.starts_with(|c: char| "aeiouAEIOU".contains(c)) => format!("an {r}"),
                _ => w,
            }
        };
        let build = match p["build"] {
            "regular" => "a",
            "slim" => "a slim",
            _ => "a broad",
        };
        let beard = match p["beard"] {
            "none" => String::new(),
            "full" => " and a full beard".into(),
            "mustache" => " and a moustache".into(),
            b => format!(" and a {b}"),
        };
        words = format!("{build} {} with {hair}{beard}{}", if body == "f" { "woman" } else { "man" }, if p["glasses"] == "1" { ", glasses" } else { "" });
    }
    let mut kit = Vec::new();
    if body == "giant" && p["armour"] == "none" {
        kit.push("bare-chested".to_string());
    } else if p["armour"] == "none" {
        kit.push(format!("in {}", match p["outfit"] {
            "labcoat" => "a lab coat".to_string(),
            "armor" => "armour".to_string(),
            o => format!("a {o}"),
        }));
    } else {
        kit.push(format!("in {}", match p["armour"] {
            "chain" => "chain mail".to_string(),
            "robe" => "a robe".to_string(),
            a => format!("{a} armour"),
        }));
    }
    if p["weapon"] != "none" {
        kit.push(format!("with a{} {}{}", if p["weapon"] == "axe" { "n" } else { "" }, p["weapon"], if p["shield"] != "none" { " and a shield" } else { "" }));
    } else if p["shield"] != "none" {
        kit.push("with a shield".into());
    }
    Some(cap(format!("{words}, {}", kit.join(", "))))
}

/// public/personality.js cleanPersonality.
pub(crate) fn personality(v: Option<&Value>) -> Value {
    let mut o = Map::new();
    for d in tables()["dials"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let x = v.and_then(|p| get(p, d));
        let ok = x.and_then(Value::as_f64).filter(|n| js::is_integer(x) && (0.0..=4.0).contains(n));
        o.insert(d.into(), ok.map(num).unwrap_or(json!(2)));
    }
    Value::Object(o)
}

/// server.js workshopView: ComfyUI workflows in inn/workshop that are API exports.
fn workshop_view(cfg: &Value) -> Value {
    let dir = dir_of(cfg, "innDir").join("workshop");
    let mut count = 0;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.to_lowercase().ends_with(".json") {
                continue;
            }
            let ok = js::read_json_strict(&e.path()).is_some_and(|wf| !wf.is_null() && !(truthy(get(&wf, "nodes")) && truthy(get(&wf, "links"))));
            if ok {
                count += 1;
            }
        }
    }
    let port = number(at(cfg, &["workshop", "port"]));
    json!({
        "enabled": is_true(at(cfg, &["workshop", "enabled"])),
        "port": if port.is_finite() && port != 0.0 { num(port) } else { json!(8188) },
        "folder": pv(&dir),
        "count": count
    })
}

/// server.js memoryBanksView with recall.js banks: the general bank and one per project, with their line counts.
fn memory_banks_view(cfg: &Value) -> Value {
    let file = dir_of(cfg, "memoryFile");
    let text = match std::fs::read(&file) {
        Ok(bytes) if !bytes.starts_with(b"BOBVAULT1\n") => String::from_utf8_lossy(&bytes).into_owned(),
        _ => String::new(),
    };
    let mut banks: Vec<(String, u64)> = vec![(String::new(), 0)];
    if let Some(p) = get(cfg, "projects").and_then(Value::as_object) {
        for k in p.keys() {
            if !banks.iter().any(|(n, _)| n == k) {
                banks.push((k.clone(), 0));
            }
        }
    }
    for raw in text.split('\n') {
        let raw = raw.trim_end_matches(js::is_js_space);
        if js::trim(raw).is_empty() || raw.trim_start_matches(js::is_js_space).starts_with('#') || js::len16(&fact_text(raw)) <= 3 {
            continue;
        }
        let project = project_of(raw);
        let name = if project.is_empty() {
            String::new()
        } else {
            banks.iter().map(|(n, _)| n).find(|n| !n.is_empty() && norm_name(n) == norm_name(&project)).cloned().unwrap_or(project)
        };
        match banks.iter_mut().find(|(n, _)| *n == name) {
            Some(bk) => bk.1 += 1,
            None => banks.push((name, 1)),
        }
    }
    json!({
        "banks": banks.into_iter().map(|(name, lines)| json!({ "name": name, "lines": lines })).collect::<Vec<_>>(),
        "last": null,
        "file": pv(&file)
    })
}

/// topics.js normName.
fn norm_name(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out
}

/// recall.js projectOf: `[project: name]`, any case.
fn project_of(line: &str) -> String {
    let low = line.to_lowercase();
    let mut from = 0;
    while let Some(i) = low[from..].find("[project:") {
        let start = from + i + "[project:".len();
        let rest = &line[start..];
        let body = rest.trim_start_matches(js::is_js_space);
        if let Some(end) = body.find(']') {
            if end > 0 {
                return js::trim(&body[..end]).to_string();
            }
        }
        from = start;
    }
    String::new()
}

/// recall.js factText: the line without its bullet, tags and dates, spaces squashed.
fn fact_text(line: &str) -> String {
    let t = line.trim_start_matches(js::is_js_space);
    let t = t.strip_prefix(['-', '*']).map(|r| r.trim_start_matches(js::is_js_space)).unwrap_or(line);
    let mut out = String::new();
    let mut rest = t;
    while !rest.is_empty() {
        if rest.starts_with('[') {
            let low = rest.to_lowercase();
            let tag = ["[topic:", "[project:", "[from:", "[until:"].iter().find(|p| low.starts_with(**p));
            if let Some(p) = tag {
                if let Some(end) = rest[p.len()..].find(']') {
                    rest = &rest[p.len() + end + 1..];
                    continue;
                }
            }
            if low.starts_with("[always]") {
                rest = &rest[8..];
                continue;
            }
        }
        if rest.starts_with('(') {
            let b = rest.as_bytes();
            let date = b.len() >= 12 && b[11] == b')' && b[5] == b'-' && b[8] == b'-' && [1, 2, 3, 4, 6, 7, 9, 10].iter().all(|i| b[*i].is_ascii_digit());
            if date {
                rest = &rest[12..];
                continue;
            }
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    js::trim(&js::squash_space(&out)).to_string()
}

/// engine-extras.js readingPick (for every brain: the pick saved for no brain in particular, else the general one).
fn reading_pick(cfg: &Value) -> &'static str {
    let mine = at(cfg, &["readingFor", ""]);
    js::str_in(mine, READING_PICKS).or_else(|| js::str_in(get(cfg, "readingSpeed"), READING_PICKS)).and_then(|p| READING_PICKS.iter().copied().find(|x| *x == p)).unwrap_or("normal")
}

/// engine-extras.js readingChoice(...).steps, with no prompts read yet.
fn reading_steps(cfg: &Value, pick: &str) -> u32 {
    match pick {
        "faster" => return 2048,
        "fastest" => return 4096,
        "auto" => {}
        _ => return 0,
    }
    if is_true(get(cfg, "sharedGraphics")) {
        return 0;
    }
    let vram = number(get(cfg, "gpuVramGB"));
    let gb = if vram.is_finite() && vram != 0.0 { vram } else { number(get(cfg, "cardGB")) };
    let gb = if gb.is_finite() { gb } else { 0.0 };
    if gb < 6.0 {
        0
    } else if gb < 12.0 {
        2048
    } else {
        4096
    }
}

/// engine-extras-run.js currentEngineNote.
fn engine_note(cfg: &Value) -> String {
    if get(cfg, "engine").and_then(Value::as_str) == Some("ollama") {
        return String::new();
    }
    let agent = dir_of(cfg, "agentDir");
    let exe = at(cfg, &["llamacpp", "exe"]).and_then(Value::as_str).unwrap_or("");
    let be = js::resolve(&agent.join("brain-engine"));
    let on_be = !exe.is_empty() && {
        let e = js::resolve(Path::new(exe));
        e != be && e.starts_with(&be)
    };
    let (id, dir) = if on_be { ("brainengine", "brain-engine") } else { ("llamacpp", "llama.cpp") };
    let marker = js::read_json_strict(&agent.join(dir).join(format!("bob-{id}.json")));
    let v = marker.as_ref().and_then(|m| get(m, "version")).filter(|v| truthy(Some(v))).map(|v| string(Some(v))).unwrap_or_default();
    if v.is_empty() {
        return String::new();
    }
    if id == "brainengine" {
        let n = brain_engine_number(&v);
        return tables()["brainEngineNotes"].get(n.to_string()).and_then(Value::as_str).unwrap_or("").to_string();
    }
    format!("Moves to {v}, the llama.cpp build this Bob was tested with: its fixes and speed-ups, nothing for you to change.")
}
/// engine-extras.js plainEngineNotes(id, { to }) with no release notes: what an engine update means, in plain words.
pub(crate) fn plain_engine_note(id: &str, to: &str) -> String {
    if id == "brainengine" {
        let n = brain_engine_number(to);
        return tables()["brainEngineNotes"].get(n.to_string()).and_then(Value::as_str).unwrap_or("").to_string();
    }
    if id == "llamacpp" && !to.is_empty() {
        return format!("Moves to {to}, the llama.cpp build this Bob was tested with: its fixes and speed-ups, nothing for you to change.");
    }
    String::new()
}

/// public/engine-name.js brainEngineBuild(tag).n.
fn brain_engine_number(tag: &str) -> u64 {
    let s = js::trim(tag);
    // Lamplight's release names: "lamplight-<n>b<base>" since 48, "brain-engine-<n>b<base>" before.
    let Some(rest) = s.strip_prefix("lamplight-").or_else(|| s.strip_prefix("brain-engine-")) else { return 0 };
    let digits = |x: &str| !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit());
    if let Some((a, c)) = rest.split_once('b') {
        if digits(a) && digits(c) {
            return a.parse().unwrap_or(0);
        }
    }
    if let Some(n) = rest.strip_prefix('v').filter(|n| digits(n)) {
        return n.parse().unwrap_or(0);
    }
    0
}

/// parts3d.js findOpenscad: whether OpenSCAD is on this computer.
fn find_openscad(cfg: &Value, m: &Machine) -> bool {
    let os = m.os();
    if m.env("BOB_OPENSCAD").is_some_and(|p| !p.is_empty() && js::is_file(Path::new(p))) {
        return true;
    }
    let names: &[&str] = if os == "win" { &["openscad.com", "openscad.exe"] } else { &["openscad", "OpenSCAD"] };
    let has = |d: &Path| names.iter().any(|n| js::is_file(&d.join(n)));
    let agent = get(cfg, "agentDir").and_then(Value::as_str).unwrap_or("");
    if !agent.is_empty() {
        let own = Path::new(agent).join("openscad");
        let kids: Vec<String> = std::fs::read_dir(&own).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        if has(&own) || kids.iter().any(|k| has(&own.join(k))) {
            return true;
        }
        if os == "linux" && kids.iter().any(|k| k.to_lowercase().ends_with(".appimage") && js::is_file(&own.join(k))) {
            return true;
        }
    }
    if os == "win" {
        let bases: Vec<PathBuf> = [m.env("ProgramFiles").map(PathBuf::from), m.env("ProgramFiles(x86)").map(PathBuf::from), m.env("LOCALAPPDATA").map(|l| Path::new(l).join("Programs"))].into_iter().flatten().filter(|p| !p.as_os_str().is_empty()).collect();
        if bases.iter().any(|base| has(&base.join("OpenSCAD")) || has(&base.join("OpenSCAD (Nightly)"))) {
            return true;
        }
    }
    if os == "mac" {
        let home = m.env("HOME").unwrap_or("");
        for app in [PathBuf::from("/Applications/OpenSCAD.app"), Path::new(home).join("Applications").join("OpenSCAD.app"), PathBuf::from("/Applications/OpenSCAD-Nightly.app")] {
            if js::exists(&app.join("Contents").join("MacOS").join("OpenSCAD")) {
                return true;
            }
        }
    }
    let path = m.env("PATH").filter(|p| !p.is_empty()).or_else(|| m.env("Path")).unwrap_or("");
    let sep = if m.platform == "win32" { ';' } else { ':' };
    path.split(sep).filter(|d| !d.is_empty()).any(|d| has(Path::new(d)))
}

fn venv_python(dir: &Path, os: &str) -> PathBuf {
    if os == "win" {
        dir.join("Scripts").join("python.exe")
    } else {
        dir.join("bin").join("python")
    }
}

/// model3d.js model3dReady.
fn model3d_ready(cfg: &Value, m: &Machine) -> bool {
    let shop = dir_of(cfg, "agentDir").join("3d-workshop");
    let ready = js::read_json_strict(&shop.join("ready.json")).is_some_and(|r| truthy(get(&r, "ready")));
    let models = if truthy(get(cfg, "bobModelsDir")) { dir_of(cfg, "bobModelsDir") } else { dir_of(cfg, "agentDir").join("models") };
    ready && venv_python(&shop.join("venv"), m.os()).exists() && models.join("3d").join("TRELLIS.2-4B").join("bob-pipeline.json").exists()
}

/// tool-learn.js scorecard: each tool's wins and misses, most misses first.
fn scorecard(data: &Path) -> Vec<Value> {
    let j = std::fs::read_to_string(data.join("tool-learning.json")).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok());
    let tools = j.as_ref().and_then(|j| get(j, "tools")).filter(|t| t.is_object() || t.is_array()).cloned().unwrap_or(json!({}));
    let mut rows: Vec<Value> = js::spread(Some(&tools))
        .into_iter()
        .map(|(name, t)| {
            let n = |k: &str| {
                let v = get(&t, k);
                if truthy(v) {
                    v.unwrap().clone()
                } else {
                    json!(0)
                }
            };
            let (wins, misses) = (n("wins"), n("misses"));
            let notes = { let v = get(&t, "notes"); if truthy(v) { v.unwrap().clone() } else { json!([]) } };
            let often = truthy(Some(&t)) && number(Some(&misses)) >= 3.0 && number(Some(&misses)) > number(Some(&wins));
            json!({ "name": name, "wins": wins, "misses": misses, "notes": notes, "often": often })
        })
        .collect();
    rows.sort_by(|a, b| {
        let f = |v: &Value, k: &str| number(get(v, k));
        f(b, "misses").partial_cmp(&f(a, "misses")).unwrap_or(std::cmp::Ordering::Equal).then(f(b, "wins").partial_cmp(&f(a, "wins")).unwrap_or(std::cmp::Ordering::Equal)).then_with(|| locale_cmp(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")))
    });
    rows
}

/// String.prototype.localeCompare, close enough for names: case folded first, then lower case before upper.
pub fn locale_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| b.cmp(a))
}

const KEEP_DELETED_MS: f64 = 30.0 * 24.0 * 60.0 * 60_000.0;

/// howtos.js: (live how-tos, how-tos on the Recently deleted shelf). Those past their 30 days are left out, as Node
/// drops them when it reads the file.
fn howtos(data: &Path) -> (usize, usize) {
    let list = js::read_json_strict(&data.join("howtos.json")).and_then(|d| get(&d, "howtos").and_then(Value::as_array).cloned()).unwrap_or_default();
    let now = js::now_ms();
    let keep: Vec<&Value> = list.iter().filter(|r| !(truthy(get(r, "deleted")) && now - number(get(r, "deleted")) > KEEP_DELETED_MS)).collect();
    let deleted = keep.iter().filter(|r| truthy(get(r, "deleted"))).count();
    (keep.len() - deleted, deleted)
}

/// own-kit.js ownKitCounts: the tools Bob made (selftools.json) and his how-tos, live and on the shelf.
fn own_kit(data: &Path, howtos_live: usize, howtos_shelf: usize) -> Value {
    let approved = js::read_json_strict(&data.join("selftools.json")).filter(Value::is_object).unwrap_or(json!({}));
    let all = approved.as_object().unwrap();
    if all.values().any(Value::is_null) {
        return json!({ "tools": 0, "howtos": 0, "deleted": 0 });
    }
    let now = js::now_ms();
    let deleted_at = |a: &Value| get(a, "deleted").filter(|d| truthy(Some(d))).map(|d| number(Some(d)));
    let tools = all.values().filter(|a| deleted_at(a).is_none()).count();
    let shelf = all.values().filter(|a| deleted_at(a).is_some_and(|d| now - d <= KEEP_DELETED_MS || (now - d).is_nan())).count();
    json!({ "tools": tools, "howtos": howtos_live, "deleted": shelf + howtos_shelf })
}

/// engine-keeper.js view, idle: when the engines were last checked, and nothing waiting.
fn engine_updates(cfg: &Value) -> Value {
    let st = js::read_json_strict(&dir_of(cfg, "agentDir").join("engine-updates.json"));
    let last = st.as_ref().map(|s| number(get(s, "lastCheck"))).filter(|n| n.is_finite() && *n != 0.0).unwrap_or(0.0);
    let err = st.as_ref().and_then(|s| get(s, "lastError")).filter(|e| truthy(Some(e))).map(|e| string(Some(e))).unwrap_or_default();
    json!({
        "auto": not_false(at(cfg, &["engineUpdates", "auto"])),
        "lastCheck": if last != 0.0 { js::iso_time(last) } else { String::new() },
        "lastError": err,
        "waiting": []
    })
}

/// brain-mode.js keepTime.
pub(crate) fn keep_time(cfg: &Value) -> String {
    let k = match get(cfg, "ollamaKeepAlive") {
        None | Some(Value::Null) => "5m".to_string(),
        v => string(v),
    };
    let ok = k.len() >= 2 && k[..k.len() - 1].bytes().all(|c| c.is_ascii_digit()) && matches!(k.as_bytes()[k.len() - 1], b's' | b'm' | b'h');
    if ok {
        k
    } else {
        "5m".into()
    }
}
/// brain-mode.js brainMode.
pub(crate) fn brain_mode(cfg: &Value) -> &'static str {
    let keep = get(cfg, "ollamaKeepAlive");
    if get(cfg, "brainMode").and_then(Value::as_str) == Some("always") || (keep.is_some() && string(keep) == "-1") {
        "always"
    } else {
        "wake"
    }
}

fn with_id(id: &str, x: &Value, mac: bool) -> Value {
    let mut o = Map::new();
    o.insert("id".into(), s(id));
    o.extend(x.as_object().cloned().unwrap_or_default());
    if mac {
        if let Some(w) = x.get("whatMac").filter(|w| truthy(Some(w))) {
            o.insert("what".into(), w.clone());
        }
    }
    Value::Object(o)
}

/// sessions.js sessionBrains(cfg, { picked: true }).
fn session_brains(cfg: &Value) -> Value {
    let sb = get(cfg, "sessionBrains").cloned().unwrap_or(Value::Null);
    let pick = |k: &str| get(&sb, k);
    let small = match pick("small") {
        Some(Value::String(x)) if x.is_empty() => s(""),
        v if truthy(v) => v.unwrap().clone(),
        _ => s("gemma4:e4b"),
    };
    let gaming = match pick("gaming") {
        Some(Value::String(x)) if x.is_empty() => s(""),
        v if truthy(v) && !string(v).to_lowercase().contains("e4b") => v.unwrap().clone(),
        _ => s("qwen3-4b"),
    };
    let or_empty = |k: &str| if truthy(pick(k)) { pick(k).unwrap().clone() } else { s("") };
    json!({ "small": small, "gaming": gaming, "coding": or_empty("coding"), "office": or_empty("office"), "deep": or_empty("deep") })
}

/// server.js speedView: llama.cpp's speed settings as the app shows them.
fn speed_view(cfg: &Value, m: &Machine) -> Value {
    let lc = get(cfg, "llamacpp").cloned().unwrap_or(json!({}));
    let or_null = |k: &str| or(get(&lc, k), &Value::Null).clone();
    let exe = get(&lc, "exe").filter(|e| truthy(Some(e))).map(|e| string(Some(e))).unwrap_or_default();
    let on_be = exe.contains("/brain-engine/") || exe.contains("\\brain-engine\\") || exe.contains("/brain-engine\\") || exe.contains("\\brain-engine/");
    json!({
        "fit": get(&lc, "fit").filter(|f| f.is_boolean()).cloned().unwrap_or(Value::Null),
        "threads": or_null("threads"), "batch": or_null("batch"), "ubatch": or_null("ubatch"), "ctx": or_null("ctx"),
        "draft": or(get(&lc, "draft"), &json!({ "enabled": false, "model": "", "max": 16, "min": 1, "ngld": 99 })).clone(),
        "modelArgs": or(get(&lc, "modelArgs"), &json!({})).clone(),
        "args": or_null("args"),
        "turbo": or(get(&lc, "turbo"), &json!({})).clone(),
        "expertsPerWord": or(get(&lc, "expertsPerWord"), &json!({})).clone(),
        "trainer": trainer_ok(cfg, m),
        "brainEngine": not_false(get(&lc, "brainEngine")),
        "onBrainEngine": on_be
    })
}

/// lab-teach.js trainerState(cfg).ok.
fn trainer_ok(cfg: &Value, m: &Machine) -> bool {
    let dir = dir_of(cfg, "agentDir").join("trainer");
    let Some(rec) = js::read_json_strict(&dir.join("trainer.json")) else { return false };
    let py = match get(&rec, "python").filter(|p| truthy(Some(p))) {
        Some(p) => dir.join(string(Some(p))),
        None if m.os() == "win" => dir.join("python-signed").join("python.exe"),
        None => venv_python(&dir.join("venv"), m.os()),
    };
    truthy(get(&rec, "ok")) && py.exists() && dir.join("llama.cpp").join("convert_hf_to_gguf.py").exists()
}

/// platform.js features.
fn features(os: &str) -> Value {
    let table: [(&str, &[&str]); 8] = [
        ("defender", &["win"]),
        ("appsHand", &["win", "mac", "linux"]),
        ("wakeTask", &["win"]),
        ("gamingCard", &["win", "linux"]),
        ("updateBob", &["win", "mac", "linux"]),
        ("uninstall", &["win"]),
        ("pcCheck", &["win"]),
        ("ownEngines", &["win", "mac", "linux"]),
    ];
    Value::Object(table.iter().map(|(k, oses)| (k.to_string(), b(oses.contains(&os)))).collect())
}

/// config.js isInside, on real paths (a path not there yet keeps its parent's real path).
fn real(p: &Path) -> PathBuf {
    if let Ok(r) = std::fs::canonicalize(p) {
        #[cfg(windows)]
        let r = crate::js::real(&r);
        return r;
    }
    match (p.parent(), p.file_name()) {
        (Some(parent), Some(name)) if parent != p => real(parent).join(name),
        _ => p.to_path_buf(),
    }
}
pub(crate) fn is_inside(root: &Path, target: &Path) -> bool {
    let (r, t) = (real(&js::resolve(root)), real(&js::resolve(target)));
    t == r || t.starts_with(&r)
}

/// The projects list, without the code copies.
fn project_list(cfg: &Value) -> Value {
    let root = dir_of(cfg, "innDir").join("own-code");
    let list: Vec<Value> = js::spread(get(cfg, "projects"))
        .into_iter()
        .filter(|(_, p)| !is_inside(&root, Path::new(&string(Some(p)))))
        .map(|(name, p)| {
            let missing = !Path::new(&string(Some(&p))).exists();
            json!({ "name": name, "path": p, "missing": missing })
        })
        .collect();
    Value::Array(list)
}

// ---------------------------------------------------------------- Work on repositories (self-work.js)

const JOB_NAMES: &[(&str, &str)] = &[("bob", "Brain"), ("small", "Quick brain"), ("deep", "Deep thinking"), ("tinker", "Coding"), ("reviewer", "Review"), ("eyes", "Seeing pictures"), ("ledger", "Spreadsheets"), ("scout", "Research"), ("painter", "Prompt writer")];
const GROUPS: [&str; 4] = ["big", "jobs", "here", "get"];

fn is_bobert(s: &str) -> bool {
    s.to_lowercase().contains("bobert")
}
/// self-work.js isStockQwen35.
fn is_stock_qwen35(s: &str) -> bool {
    let low = s.to_lowercase();
    if ["heretic", "abliter", "distill", "opus"].iter().any(|w| low.contains(w)) {
        return false;
    }
    let Some(rest) = low.strip_prefix("qwen3.") else { return false };
    let Some(rest) = rest.strip_prefix('5').or_else(|| rest.strip_prefix('6')) else { return false };
    let Some(rest) = rest.strip_prefix("-35b").or_else(|| rest.strip_prefix(":35b")) else { return false };
    let rest = rest.strip_prefix("-a3b").unwrap_or(rest);
    // (?:[-_](?:q\d\w*|ud\w*|instruct))*
    let mut r = rest;
    while !r.is_empty() {
        let Some(t) = r.strip_prefix(['-', '_']) else { return false };
        let word_len = |x: &str| x.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').count();
        if let Some(x) = t.strip_prefix("instruct") {
            r = x;
        } else if t.starts_with('q') && t[1..].starts_with(|c: char| c.is_ascii_digit()) {
            r = &t[1 + word_len(&t[1..])..];
        } else if let Some(x) = t.strip_prefix("ud") {
            r = &x[word_len(x)..];
        } else {
            return false;
        }
    }
    true
}

struct Pick {
    id: String,
    name: String,
    size: f64,
    here: bool,
    own: bool,
    in_job: bool,
    ollama: String,
    jobs: Vec<String>,
}

/// The catalogue Bob shows: the shipped list, the newest list laid over it while list updates are on, and the brains
/// the owner added.
fn shown_catalog(cfg: &Value) -> Vec<Value> {
    let shipped = config::catalog();
    let mut models = shipped["models"].as_array().cloned().unwrap_or_default();
    if not_false(get(cfg, "catalogUpdates")) {
        if let Some(latest) = latest_list(cfg, shipped) {
            if string(get(&latest, "updated")) > string(get(shipped, "updated")) {
                for x in latest["models"].as_array().cloned().unwrap_or_default() {
                    let mut y = x.as_object().cloned().unwrap_or_default();
                    y.insert("fromLatest".into(), b(true));
                    match models.iter().position(|m| m.get("id") == x.get("id")) {
                        Some(i) => models[i] = Value::Object(y),
                        None => models.push(Value::Object(y)),
                    }
                }
            }
        }
    }
    models.retain(|m| m.get("added") != Some(&Value::Bool(true)));
    for e in config::clean_added(get(cfg, "catalogAdded")) {
        if !models.iter().any(|m| m.get("id") == e.get("id")) {
            models.push(e);
        }
    }
    models
}

/// catalog-update.js CatalogUpdates.saved: inn/bob/catalog-latest.json when it passes checkList.
fn latest_list(cfg: &Value, shipped: &Value) -> Option<Value> {
    let j = js::read_json_strict(&dir_of(cfg, "dataDir").join("catalog-latest.json"))?;
    let models = j.get("models")?.as_array()?;
    let date = |s: &str| s.len() == 10 && s.bytes().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == b'-' } else { c.is_ascii_digit() });
    if !date(&string(j.get("updated"))) {
        return None;
    }
    let known = shipped["models"].as_array().cloned().unwrap_or_default();
    for mdl in models {
        let ship = known.iter().find(|k| k.get("id") == mdl.get("id") && mdl.get("id").is_some());
        if !bad_model(mdl, ship).is_empty() {
            return None;
        }
    }
    if let Some(bb) = j.get("bigBrains").and_then(Value::as_array) {
        for x in bb {
            let repo = string(x.get("hf"));
            let repo_ok = repo.split_once('/').is_some_and(|(a, c)| [a, c].iter().all(|p| !p.is_empty() && p.chars().all(|ch| js::word(ch) || ch == '.' || ch == '-')) && !c.contains('/'));
            if !id_ok(&string(x.get("id"))) || !x.get("name").is_some_and(Value::is_string) || !repo_ok || x.get("minBob").is_some_and(|v| !v.is_null() && !ver_ok(&string(Some(v)))) {
                return None;
            }
        }
    }
    let version = tables()["version"]["label"].as_str().unwrap_or("");
    let fits: Vec<Value> = models.iter().filter(|mm| !needs_newer(mm, version)).cloned().collect();
    Some(json!({ "updated": j["updated"], "models": fits }))
}
fn id_ok(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|f| f.is_ascii_lowercase() || f.is_ascii_digit()) && s.len() <= 64 && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || matches!(x, '.' | '_' | '-'))
}
fn ver_ok(s: &str) -> bool {
    let p: Vec<&str> = s.split('.').collect();
    p.len() == 3 && p.iter().zip([3, 3, 5]).all(|(x, n)| (1..=n).contains(&x.len()) && x.bytes().all(|c| c.is_ascii_digit()))
}
fn needs_newer(mdl: &Value, version: &str) -> bool {
    let Some(min) = get(mdl, "minBob").filter(|v| truthy(Some(v))) else { return false };
    if version.is_empty() || !ver_ok(version) {
        return false;
    }
    let parts = |s: &str| s.split('.').map(|x| x.parse::<f64>().unwrap_or(f64::NAN)).collect::<Vec<f64>>();
    let (x, y) = (parts(version), parts(&string(Some(min))));
    for i in 0..3 {
        let a = x.get(i).copied().filter(|v| *v != 0.0 && !v.is_nan()).unwrap_or(0.0);
        let c = y.get(i).copied().filter(|v| *v != 0.0 && !v.is_nan()).unwrap_or(0.0);
        if a != c {
            return a < c;
        }
    }
    false
}
/// catalog-update.js badModel ('' when the entry is fine).
fn bad_model(mdl: &Value, shipped: Option<&Value>) -> &'static str {
    if !mdl.is_object() {
        return "not a brain";
    }
    if !id_ok(&js::string_or_empty(get(mdl, "id"))) {
        return "no proper id";
    }
    match get(mdl, "name").and_then(Value::as_str) {
        Some(n) if !js::trim(n).is_empty() && js::len16(n) <= 80 => {}
        _ => return "no name",
    }
    if !get(mdl, "family").and_then(Value::as_str).is_some_and(|f| !js::trim(f).is_empty()) {
        return "no family";
    }
    if !get(mdl, "category").is_some_and(|c| c.as_str().is_some_and(|c| !c.is_empty())) {
        return "no category";
    }
    let files_of = |x: &Value| get(x, "files").filter(|f| truthy(Some(f))).cloned().unwrap_or(json!([]));
    let into_of = |x: &Value| get(x, "into").filter(|f| truthy(Some(f))).cloned().unwrap_or(s(""));
    let same = shipped.is_some_and(|sh| files_of(sh) == files_of(mdl) && into_of(sh) == into_of(mdl));
    if is_true(get(mdl, "own")) || (is_true(get(mdl, "madeByBob")) && !(same && is_true(shipped.and_then(|sh| get(sh, "madeByBob"))))) {
        return "claims to be yours or Bob's own";
    }
    if truthy(get(mdl, "into")) && !same {
        return "wants its own folder";
    }
    if get(mdl, "published").is_some_and(|p| !p.is_null() && !p.as_str().is_some_and(|d| d.len() == 10 && d.bytes().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == b'-' } else { c.is_ascii_digit() }))) {
        return "bad release date";
    }
    if get(mdl, "minBob").is_some_and(|v| !v.is_null() && !ver_ok(&string(Some(v)))) {
        return "bad minBob";
    }
    let files = if same { vec![] } else { files_of(mdl).as_array().cloned().unwrap_or_default() };
    if !same && files.is_empty() && !truthy(get(mdl, "ollama")) {
        return "no files";
    }
    for f in files {
        let url = js::string_or_empty(get(&f, "url"));
        let pinned = url.strip_prefix("https://huggingface.co/").is_some_and(|r| {
            let p: Vec<&str> = r.splitn(5, '/').collect();
            let seg = |x: &str| !x.is_empty() && x.chars().all(|c| js::word(c) || c == '.' || c == '-');
            p.len() == 5 && seg(p[0]) && seg(p[1]) && p[2] == "resolve" && p[3].len() == 40 && p[3].bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) && !p[4].is_empty() && !p[4].chars().any(|c| c == '?' || c == '#' || js::is_js_space(c))
        });
        if !pinned {
            return "a file isn't pinned to an exact commit";
        }
        if !(js::is_integer(get(&f, "bytes")) && number(get(&f, "bytes")) > 0.0) {
            return "a file has no size";
        }
        let sha = js::string_or_empty(get(&f, "sha256"));
        if !(sha.len() == 64 && sha.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))) {
            return "a file has no sha256";
        }
    }
    ""
}

/// self-work.js gatherBrains: every brain the picker offers, in picker order.
fn gather_brains(cfg: &Value) -> Vec<(Pick, &'static str)> {
    let cmap = cfg.as_object().cloned().unwrap_or_default();
    let mut list: Vec<Pick> = Vec::new();
    // Own files that are here.
    for o in config::clean_own_models(get(cfg, "ownModels")) {
        let gguf = o["gguf"].as_str().unwrap_or("");
        let Ok(meta) = std::fs::metadata(gguf) else { continue };
        if !meta.is_file() {
            continue;
        }
        let id = string(o.get("id"));
        if id.is_empty() || list.iter().any(|p| p.id == id) {
            continue;
        }
        let name = o["name"].as_str().filter(|n| !n.is_empty()).map(String::from).unwrap_or_else(|| id.clone());
        list.push(Pick { id, name, size: js::round(meta.len() as f64 / 1e9 * 10.0) / 10.0, here: true, own: true, in_job: false, ollama: String::new(), jobs: vec![] });
    }
    for e in shown_catalog(cfg) {
        let text_brain = js::str_in(get(&e, "category"), &["chat", "coding"]).is_some()
            && !truthy(get(&e, "diffusion"))
            && js::concat_list(get(&e, "files")).iter().any(|f| get(f, "role").and_then(Value::as_str) == Some("gguf"))
            && (get(&e, "naughty") != Some(&Value::Bool(true)) || is_true(get(cfg, "naughtyList")));
        if !text_brain {
            continue;
        }
        let id = string(get(&e, "id"));
        if id.is_empty() || list.iter().any(|p| p.id == id) {
            continue;
        }
        let f = config::catalog_file_for(&cmap, &id);
        let gguf = f.as_ref().and_then(|f| f.get("gguf")).and_then(Value::as_str).map(String::from);
        let listed = number(get(&e, "sizeGB"));
        let listed = if listed.is_finite() { listed } else { 0.0 };
        let size = match &gguf {
            Some(g) => std::fs::metadata(g).map(|m| js::round(m.len() as f64 / 1e9 * 10.0) / 10.0).ok().filter(|x| *x != 0.0).unwrap_or(listed),
            None => listed,
        };
        let name = if truthy(get(&e, "name")) { string(get(&e, "name")) } else { id.clone() };
        let ollama = if truthy(get(&e, "ollama")) { string(get(&e, "ollama")) } else { String::new() };
        list.push(Pick { id, name, size, here: gguf.is_some(), own: false, in_job: false, ollama, jobs: vec![] });
    }
    for (job, mm) in js::spread(get(cfg, "models")) {
        let Some(mm) = mm.as_str().filter(|x| !x.is_empty()) else { continue };
        let i = list.iter().position(|b| b.id == mm).or_else(|| list.iter().position(|b| !b.ollama.is_empty() && (b.ollama == mm || format!("{}:latest", b.ollama) == mm || b.ollama == format!("{mm}:latest"))));
        let i = match i {
            Some(i) => i,
            None => {
                list.push(Pick { id: mm.into(), name: mm.into(), size: 0.0, here: true, own: false, in_job: false, ollama: String::new(), jobs: vec![] });
                list.len() - 1
            }
        };
        let label = JOB_NAMES.iter().find(|(k, _)| *k == job).map(|(_, l)| l.to_string()).unwrap_or(job);
        if !list[i].jobs.contains(&label) {
            list[i].jobs.push(label);
        }
        list[i].in_job = true;
    }
    // bigBrains: the Bobert and stock Qwen 35B ones that are here.
    let big: Vec<String> = list.iter().filter(|p| p.here && (is_bobert(&p.id) || is_bobert(&p.name) || is_stock_qwen35(&p.id))).map(|p| p.id.clone()).collect();
    let mut out: Vec<(Pick, &'static str)> = list
        .into_iter()
        .map(|p| {
            let g = if big.contains(&p.id) {
                "big"
            } else if !p.here {
                "get"
            } else if p.own || p.in_job {
                "jobs"
            } else {
                "here"
            };
            (p, g)
        })
        .collect();
    out.sort_by(|(a, ga), (c, gc)| {
        let gi = |g: &str| GROUPS.iter().position(|x| *x == g).unwrap_or(9);
        let bob = |p: &Pick| (is_bobert(&p.id) || is_bobert(&p.name)) as u8;
        gi(ga).cmp(&gi(gc)).then(bob(c).cmp(&bob(a))).then(c.size.partial_cmp(&a.size).unwrap_or(std::cmp::Ordering::Equal)).then_with(|| locale_cmp(&a.name, &c.name))
    });
    out
}

/// self-work.js pickBigBrain and pickedMissing for a work_on_repo job: the brain it runs on (id, name), and the
/// picked brain's name when that one isn't downloaded yet.
pub fn repo_job_brain(cfg: &Value) -> (Option<(String, String)>, Option<String>) {
    let brains = gather_brains(cfg);
    let want = at(cfg, &["selfWork", "model"]).filter(|w| truthy(Some(w))).map(|w| string(Some(w)));
    let here: Vec<&(Pick, &str)> = brains.iter().filter(|(p, _)| p.here).collect();
    let pick = want
        .as_ref()
        .and_then(|w| here.iter().find(|(p, _)| &p.id == w).copied())
        .or_else(|| here.iter().find(|(_, g)| *g == "big").copied())
        .or_else(|| here.iter().find(|(p, _)| p.jobs.iter().any(|j| j == "Coding")).copied())
        .or_else(|| {
            let mut h = here.clone();
            h.sort_by(|(a, _), (c, _)| c.size.partial_cmp(&a.size).unwrap_or(std::cmp::Ordering::Equal));
            h.first().copied()
        });
    let missing = want.as_ref().and_then(|w| brains.iter().find(|(p, _)| &p.id == w && !p.here)).map(|(p, _)| p.name.clone());
    (pick.map(|(p, _)| (p.id.clone(), p.name.clone())), missing)
}

/// server.js selfWorkNow with self-work.js selfWorkView.
pub(crate) fn self_work_view(cfg: &Value) -> Value {
    let brains = gather_brains(cfg);
    let want = at(cfg, &["selfWork", "model"]).filter(|w| truthy(Some(w))).map(|w| string(Some(w)));
    let here: Vec<&(Pick, &str)> = brains.iter().filter(|(p, _)| p.here).collect();
    let pick = want
        .as_ref()
        .and_then(|w| here.iter().find(|(p, _)| &p.id == w).copied())
        .or_else(|| here.iter().find(|(_, g)| *g == "big").copied())
        .or_else(|| here.iter().find(|(p, _)| p.jobs.iter().any(|j| j == "Coding")).copied())
        .or_else(|| {
            let mut h = here.clone();
            h.sort_by(|(a, _), (c, _)| c.size.partial_cmp(&a.size).unwrap_or(std::cmp::Ordering::Equal));
            h.first().copied()
        });
    let missing = want.as_ref().and_then(|w| brains.iter().find(|(p, _)| &p.id == w && !p.here)).map(|(p, _)| p.name.clone()).unwrap_or_default();
    let ctx = at(cfg, &["selfWork", "ctx"]).filter(|c| js::num_in(Some(c), &[524288.0, 1048576.0])).cloned().unwrap_or(json!(524288));
    let inn = dir_of(cfg, "innDir");
    let root = inn.join("own-code");
    let cmap = cfg.as_object().cloned().unwrap_or_default();
    let mut repos = vec![json!({ "id": "bob", "name": "Bob", "source": "https://github.com/MouseWurX/Bob.git", "own": true })];
    repos.extend(config::repos_of(&cmap).into_iter().skip(1).map(|(id, name)| {
        let source = clean_repo_source(cfg, &id);
        json!({ "id": id, "name": name, "source": source, "own": false })
    }));
    let has_inn = truthy(get(cfg, "innDir"));
    let repos: Vec<Value> = repos
        .into_iter()
        .map(|mut r| {
            let id = r["id"].as_str().unwrap_or("").to_string();
            r["dir"] = if has_inn { pv(&root.join(&id)) } else { s("") };
            r["ready"] = b(has_inn && root.join(&id).join(".git").exists());
            r["patches"] = if has_inn { pv(&root.join("patches").join(&id)) } else { s("") };
            r
        })
        .collect();
    json!({
        "enabled": is_true(at(cfg, &["selfWork", "enabled"])),
        "helpers": is_true(at(cfg, &["selfWork", "helpers"])),
        "ctx": ctx,
        "ctxChoices": [524288, 1048576],
        "model": pick.map(|(p, _)| p.id.clone()).unwrap_or_default(),
        "picked": want.clone().map(Value::String).unwrap_or(s("")),
        "missing": missing,
        "brains": brains.iter().map(|(p, g)| json!({ "id": p.id, "name": p.name, "here": p.here, "group": g, "jobs": p.jobs })).collect::<Vec<_>>(),
        "maxRepos": 20,
        "repos": repos,
        "bobNet": 0
    })
}
/// The cleaned source of one of the owner's repositories (self-work.js cleanRepos keeps it with its id).
fn clean_repo_source(cfg: &Value, id: &str) -> Value {
    let cleaned = config::clean_repos(at(cfg, &["selfWork", "repos"]));
    cleaned.into_iter().find(|r| r["id"] == id).map(|r| r["source"].clone()).unwrap_or(Value::Null)
}

/// lock.js lockView, with no window open.
fn lock_view(cfg: &Value) -> Value {
    let lock = get(cfg, "lock");
    let enabled = is_true(lock.and_then(|l| get(l, "enabled")));
    let wrapped = truthy(lock.and_then(|l| get(l, "wrapped")));
    let idle = js::round(number(lock.and_then(|l| get(l, "idleMinutes"))));
    json!({
        "enabled": enabled && wrapped,
        "passcodeSet": wrapped,
        "idleMinutes": if idle.is_finite() && idle > 0.0 { num(idle.min(1440.0)) } else { json!(0) },
        "encrypt": is_true(lock.and_then(|l| get(l, "encrypt"))) && enabled,
        "open": false,
        "minLength": 4
    })
}

/// profiles.js Profiles.view, with the owner in.
fn profiles_view(cfg: &Value) -> Value {
    let lock = get(cfg, "lock");
    let lock_on = is_true(lock.and_then(|l| get(l, "enabled"))) && truthy(lock.and_then(|l| get(l, "wrapped")));
    let list: Vec<Value> = at(cfg, &["profiles", "list"])
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter(|p| {
                    let id = js::string_or_empty(get(p, "id"));
                    truthy(Some(p)) && id.len() == 12 && id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) && get(p, "name").and_then(Value::as_str).is_some_and(|n| !n.is_empty())
                })
                .map(|p| json!({ "id": p["id"], "name": p["name"], "passcode": truthy(get(p, "wrapped")) && truthy(get(p, "salt")) }))
                .collect()
        })
        .unwrap_or_default();
    let owner = js::slice(&js::string_or_empty(Some(or(get(cfg, "userName"), &s("")))), 30);
    json!({
        "on": is_true(get(cfg, "profilesOn")),
        "ownerName": if owner.is_empty() { "Owner".to_string() } else { owner },
        "lockOn": lock_on,
        "ownerLocked": lock_on && is_true(lock.and_then(|l| get(l, "encrypt"))),
        "list": list,
        "current": "main",
        "currentPasscode": false,
        "currentCodeAsked": false,
        "currentName": "",
        "guest": false,
        "max": 8,
        "minLength": 4
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_design_looks_read_as_node_words_them() {
        let samples = tables()["avatar"]["samples"].as_object().unwrap();
        assert!(samples.len() > 20);
        for (id, want) in samples {
            assert_eq!(&look_text(Some(&json!(id))), want.as_str().unwrap(), "{id}");
        }
    }

    #[test]
    fn memory_lines_count_per_project() {
        let cfg = json!({ "projects": { "Garden Planner": "/x" }, "memoryFile": "/nonexistent/m.md" });
        assert_eq!(norm_name("Garden-Planner!"), "garden planner");
        assert_eq!(project_of("- likes tea [Project: garden planner] (2026-01-02)"), "garden planner");
        assert_eq!(fact_text("- likes tea [project: x] [always] (2026-01-02)"), "likes tea");
        assert_eq!(memory_banks_view(&cfg)["banks"], json!([{ "name": "", "lines": 0 }, { "name": "Garden Planner", "lines": 0 }]));
    }

    #[test]
    fn small_views_match_node() {
        assert_eq!(keep_time(&json!({ "ollamaKeepAlive": "-1" })), "5m");
        assert_eq!(brain_mode(&json!({ "ollamaKeepAlive": -1 })), "always");
        assert_eq!(brain_engine_number("brain-engine-5b12282"), 5);
        assert_eq!(brain_engine_number("lamplight-48b12359"), 48);
        assert_eq!(brain_engine_number("brain-engine-v7"), 7);
        assert!(is_stock_qwen35("qwen3.6-35b-a3b-q3") && is_stock_qwen35("Qwen3.6-35B-A3B-UD-Q4_K_XL") && !is_stock_qwen35("qwen3.6-35b-a3b-opus-distilled"));
        assert_eq!(lab_room(Some(8 << 30))["ok"], false);
        assert_eq!(session_brains(&json!({ "sessionBrains": { "gaming": "gemma4:e4b", "small": "" } }))["gaming"], "qwen3-4b");
    }

    #[test]
    fn the_whole_view_builds_on_a_made_up_computer() {
        let dir = std::env::temp_dir().join(format!("ls-settings-{}-{}", std::process::id(), js::now_ms()));
        std::fs::create_dir_all(dir.join("home/inn/bob")).unwrap();
        std::fs::write(dir.join("config.json"), r#"{ "engine": "llamacpp", "catName": "Rex" }"#).unwrap();
        let home = crate::Home::new(dir.join("config.json"), Some(dir.join("home")), &Value::Null);
        let mut m = Machine::test();
        m.platform = "darwin".into();
        let brain = Brain::with_machine(home, m);
        let v = handle(&brain, &Call::get("/api/settings")).body;
        assert_eq!(v["catName"], "Rex");
        assert_eq!(v["os"], "mac");
        assert_eq!(v["features"]["gamingCard"], false);
        assert_eq!(v["userName"], "Tester");
        assert!(v["sessions"][4]["what"].as_str().unwrap().starts_with("Keeps memory free"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
