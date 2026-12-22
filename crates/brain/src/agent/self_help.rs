//! Bob knows his own settings (self-help.js): the bob_help tool searches the same Help text the window shows and adds
//! what is set right now, so Bob can say exactly where a switch is and whether it's on. Read-only. The Help text and
//! the fixed tables come from Bob's own files through crates/brain/tools/bob-help.mjs (data/bob-help.json).

use crate::config::{clean_checkins, clean_hands, clean_harness, clean_house_style, clean_job_helps, tables};
use crate::js;
use serde_json::Value;
use std::sync::OnceLock;

/// Bob's help tables (bob-help.json), for other parts of the brain that read them (more_tools.rs).
pub fn help_data() -> &'static Value {
    data()
}

fn data() -> &'static Value {
    static T: OnceLock<Value> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(include_str!("../../data/bob-help.json")).expect("bob-help.json is valid"))
}

fn on_off(v: bool) -> &'static str {
    if v {
        "on"
    } else {
        "off"
    }
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// self-help.js findHelp: the best entries first. A word in the title counts 5, in the search words 2, in the text 1.
pub fn find_help(query: &str, max: usize) -> Vec<&'static Value> {
    let q = query.to_lowercase();
    let words: Vec<&str> = q.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || ".+'-".contains(c))).filter(|w| w.len() > 2).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, &Value)> = data()["help"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            let (title, extra, body) = (s(e, "title").to_lowercase(), s(e, "words").to_lowercase(), s(e, "text").to_lowercase());
            let score = words.iter().map(|w| if title.contains(w) { 5 } else { 0 } + if extra.contains(w) { 2 } else { 0 } + usize::from(body.contains(w))).sum();
            (score, e)
        })
        .filter(|x| x.0 > 0)
        .collect();
    scored.sort_by_key(|x| std::cmp::Reverse(x.0));
    scored.into_iter().take(max).map(|x| x.1).collect()
}

/// self-help.js bobHelp: up to three Help entries for the topic (or the list of Help's groups), then what is set now.
pub fn bob_help(cfg: &Value, query: &str) -> String {
    let hits = find_help(query, 3);
    let body = if hits.is_empty() {
        let mut groups: Vec<&str> = Vec::new();
        for e in data()["help"].as_array().into_iter().flatten() {
            if !groups.contains(&s(e, "group")) {
                groups.push(s(e, "group"));
            }
        }
        format!("Nothing in Help matches \"{query}\". Help topics: {}.", groups.join(", "))
    } else {
        js::slice(&hits.iter().map(|e| format!("## {}\n{}", s(e, "title"), s(e, "text"))).collect::<Vec<_>>().join("\n\n"), 5000)
    };
    format!("{body}\n\n## Set right now on this replicant matrix\n{}\n\n(Help opens with F1 or Help in the left menu.)", settings_now(cfg))
}

/// harness.js harnessNow.
fn harness_now(cfg: &Value) -> String {
    let t = &data()["harness"];
    let label = |k: &str| s(&t["labels"], k).to_string();
    let v = |k: &str| clean_harness(k, cfg.get(k));
    let b = |k: &str| format!("{}: {}", label(k), on_off(v(k) == Value::Bool(true)));
    let q = v("quietHours");
    let g = v("globalAsk");
    let f = v("fadeChat");
    let keys: Vec<(String, String)> = t["askKeys"].as_array().into_iter().flatten().map(|p| (js::string(p.get(0)), js::string(p.get(1)))).collect();
    let ask = if g["on"] == true { keys.iter().find(|(k, _)| g["key"] == k.as_str()).or(keys.first()).map(|x| x.1.clone()).unwrap_or_default() } else { "off".into() };
    let fade = if f["on"] == true { format!("after {}, {}", fade_words(js::number(f.get("minutes"))), if f["mode"] == "delete" { "deleted" } else { "hidden" }) } else { "off".into() };
    [
        b("crashCatcher"),
        b("safeStart"),
        b("settingsUndo"),
        format!("{}: {}", label("quietHours"), if q["on"] == true { format!("{} to {}", s(&q, "from"), s(&q, "to")) } else { "off".into() }),
        b("weeklyReport"),
        format!("{}: {ask}", label("globalAsk")),
        b("chatPlaces"),
        b("contextNoReload"),
        b("quickFollowUps"),
        b("tryFromHere"),
        b("pinMessages"),
        b("guestChat"),
        format!("{}: {fade}", label("fadeChat")),
        b("amnesiaOffer"),
    ]
    .join("; ")
}

/// fade-chat.js fadeWords.
fn fade_words(minutes: f64) -> String {
    let m = if minutes.is_finite() { js::round(minutes).max(0.0) as u64 } else { 0 };
    let plural = |n: u64| if n == 1 { "" } else { "s" };
    if m % 1440 == 0 {
        let d = m / 1440;
        return if d % 7 == 0 && d < 28 { format!("{} week{}", d / 7, if d == 7 { "" } else { "s" }) } else { format!("{d} day{}", plural(d)) };
    }
    if m >= 60 {
        let (h, r) = (m / 60, m % 60);
        return format!("{h} hour{}{}", plural(h), if r > 0 { format!(" {r} min") } else { String::new() });
    }
    format!("{m} min")
}

/// More tools on by default in Lightsmith (docs/default-on.md): they cost nothing and send nothing out. A saved `false`
/// keeps one off. Bob shipped them off, and Text in images on for some models only.
pub const ON_HERE: &[&str] = &["passwords", "spellCheck", "meetingNotes", "pictureText"];

/// Bob's defaults for them, for tests against Bob's recordings: off where the settings don't say.
#[cfg(test)]
pub(crate) fn bob_more_tools(cfg: &mut Value) {
    let brain = cfg.pointer("/models/bob").cloned();
    if let Some(o) = cfg.as_object_mut() {
        let m = o.entry("moreTools").or_insert(serde_json::json!({}));
        if let Some(m) = m.as_object_mut() {
            for k in ON_HERE {
                let follows = data()["moreTools"]["brainDefaultOn"][*k].as_array().is_some_and(|l| l.iter().any(|b| Some(b) == brain.as_ref()));
                m.entry(*k).or_insert(Value::Bool(follows));
            }
        }
    }
}

/// more-tools.js toolOn: the calculator on unless switched off since DEFAULTS_V, a switch some brains default on
/// follows the brain until set, every other switch off until set to true.
pub fn tool_on(cfg: &Value, k: &str) -> bool {
    let t = &data()["moreTools"];
    let x = cfg.get("moreTools").filter(|v| v.is_object()).cloned().unwrap_or(Value::Null);
    let v = cfg.pointer(&format!("/moreTools/{k}"));
    if ON_HERE.contains(&k) {
        return v != Some(&Value::Bool(false));
    }
    if t["defaultOn"].as_array().is_some_and(|l| l.iter().any(|d| d == k)) {
        // !(Number(x.defaultsV) >= DEFAULTS_V): a missing or unreadable number counts as fresh.
        let fresh = js::number(x.get("defaultsV")).partial_cmp(&js::number(t.get("defaultsV"))).is_none_or(|o| o == std::cmp::Ordering::Less);
        return fresh || x.get(k) != Some(&Value::Bool(false));
    }
    if let Some(brains) = t["brainDefaultOn"].get(k).and_then(Value::as_array) {
        if !v.is_some_and(Value::is_boolean) {
            let bob = cfg.pointer("/models/bob").map(|b| js::string_or_empty(Some(b))).unwrap_or_default();
            return brains.iter().any(|b| b == bob.as_str());
        }
    }
    v == Some(&Value::Bool(true))
}

/// more-tools.js moreToolsLine: the switches on.
fn more_tools_line(cfg: &Value) -> String {
    let t = &data()["moreTools"];
    let on: Vec<&str> = t["switches"].as_array().into_iter().flatten().filter(|sw| tool_on(cfg, s(sw, "key"))).map(|sw| s(sw, "label")).collect();
    format!("🧰 More tools: {}", if on.is_empty() { "all off".to_string() } else { on.join("; ") })
}

/// public/house-style.js houseStylePrompt, as settingsNow shows it: what comes after its first ": ".
fn house_style_now(cfg: &Value) -> String {
    let c = clean_house_style(cfg.get("houseStyle"));
    let groups = &data()["house"];
    let mut parts: Vec<String> = Vec::new();
    for (g, name) in [("music", "music"), ("pictures", "pictures"), ("video", "clips"), ("sfx", "sound effects"), ("times", "times of day")] {
        let Some(o) = c.get(g).and_then(Value::as_object) else { continue };
        let fields = groups[g].as_array().cloned().unwrap_or_default();
        let said: Vec<String> = o
            .iter()
            .map(|(k, v)| {
                let f = fields.iter().find(|f| f["key"] == k.as_str()).cloned().unwrap_or(Value::Null);
                match s(&f, "kind") {
                    "seconds" => format!("{} seconds", js::string(Some(v))),
                    "choice" => f["options"].as_array().into_iter().flatten().find(|p| p.get(0) == Some(v)).map(|p| js::string(p.get(1)).to_lowercase()).filter(|t| !t.is_empty()).unwrap_or_else(|| js::string(Some(v))),
                    "time" => format!("{} = {}", s(&f, "label").to_lowercase(), js::string(Some(v))),
                    _ => js::string(Some(v)),
                }
            })
            .collect();
        parts.push(format!("{name}: {}", said.join(", ")));
    }
    if parts.is_empty() {
        return "none set (Bob picks)".into();
    }
    format!("{}. Anything the user says in the request wins.", parts.join("; "))
}

/// checkin-settings.js, as settingsNow says it: "on, every day at 09:00, 2 of your own checks".
fn checkins_now(cfg: &Value) -> String {
    let c = clean_checkins(cfg.get("checkins").filter(|v| js::truthy(Some(v))).unwrap_or(&Value::Null));
    if c["enabled"] != true {
        return "off".into();
    }
    let hours = js::number(c.get("hours"));
    let when = if c["how"] == "hours" {
        format!("every {}", if hours == 1.0 { "hour".to_string() } else { format!("{} hours", js::num_text(hours)) })
    } else {
        format!("{} at {}", if c["how"] == "weekdays" { "every weekday" } else { "every day" }, s(&c, "at"))
    };
    let n = c["own"].as_array().map_or(0, Vec::len);
    format!("on, {when}, {n} of your own check{}", if n == 1 { "" } else { "s" })
}

/// `(x || []).length` for a list in the settings.
fn count(v: Option<&Value>) -> usize {
    match v {
        Some(Value::Array(a)) => a.len(),
        Some(Value::String(t)) => js::len16(t),
        _ => 0,
    }
}

/// self-help.js settingsNow: what is set right now, in the words Settings uses. Window-only switches (Listen, Read
/// aloud, Alerts) live in the window, so they aren't listed.
pub fn settings_now(cfg: &Value) -> String {
    let t = |p: &str| cfg.pointer(p) == Some(&Value::Bool(true));
    let nf = |p: &str| cfg.pointer(p) != Some(&Value::Bool(false));
    let st = |p: &str| js::string_or_empty(cfg.pointer(p));
    let or = |p: &str, d: &str| if js::truthy(cfg.pointer(p)) { js::string(cfg.pointer(p)) } else { d.to_string() };
    let h = clean_hands(cfg.get("hands").filter(|v| js::truthy(Some(v))).unwrap_or(&Value::Null));
    let hands_on = h["enabled"] == true;
    let hands = if hands_on {
        super::guards::HANDS.iter().map(|(id, label)| format!("{label} {}", on_off(h[*id]["on"] == true))).collect::<Vec<_>>().join(", ")
    } else {
        "off (master switch off)".into()
    };
    let cloud: Vec<String> = cfg.get("cloud").and_then(Value::as_array).into_iter().flatten().filter(|c| js::truthy(c.get("enabled"))).map(|c| if c.get("name").is_none_or(Value::is_null) { String::new() } else { js::string(c.get("name")) }).collect();
    let mem_types = match cfg.get("brainMemType") {
        Some(Value::Object(o)) => o.values().filter(|v| v.as_str() != Some("standard")).count(),
        Some(Value::Array(a)) => a.iter().filter(|v| v.as_str() != Some("standard")).count(),
        _ => 0,
    };
    let hot_gb = if js::truthy(cfg.get("hotExpertsGB")) { format!(" ({} GB)", st("/hotExpertsGB")) } else { String::new() };
    let j = clean_job_helps(cfg.get("jobHelps"));
    let jobs: Vec<String> = tables()["jobHelps"]["keys"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|k| js::truthy(j.get(*k))).map(str::to_string).collect();
    let time_limit = if js::truthy(j.get("timeLimit")) { format!("; time limit {} minutes", js::string(j.get("minutes"))) } else { String::new() };
    let adv = cfg.get("adventure").cloned().unwrap_or(Value::Null);
    let picked = |o: &Value, list: &[(&str, &str)]| {
        let on: Vec<&str> = list.iter().filter(|(k, _)| o.get(*k) == Some(&Value::Bool(true))).map(|(_, n)| *n).collect();
        if on.is_empty() {
            "none".to_string()
        } else {
            on.join(", ")
        }
    };
    let extras = picked(&adv["extras"], &[("dice", "Dice you can see"), ("sounds", "Sounds"), ("voice", "Read it aloud"), ("pictures", "Pictures"), ("scenePics", "A new picture every scene"), ("portraits", "Portraits"), ("music", "Music")]);
    let rules = picked(&adv["rules"], &[("map", "A map that grows"), ("coins", "Coins and shops"), ("breath", "Catch your breath"), ("secrets", "Secret notes"), ("riddles", "Riddle rooms"), ("badges", "Badges")]);
    let hard = match adv["difficulty"].as_str() {
        Some("easy") => "Easy",
        Some("hard") => "Hard",
        _ => "Normal",
    };
    let games_talk = match cfg.pointer("/games/talk").and_then(Value::as_str) {
        Some("some") => "Now and then",
        Some("end") => "Only at the end",
        _ => "After every move",
    };
    let gaming = match cfg.get("gamingCard").and_then(Value::as_str) {
        Some("never") => "Never use the card",
        Some("always") => "Always borrow a little",
        _ => "Automatic",
    };
    let projects: Vec<String> = cfg.get("projects").and_then(Value::as_object).map(|o| o.keys().cloned().collect()).unwrap_or_default();
    let save = if js::truthy(cfg.get("saveDirMissing")) {
        format!("the picked folder {} is missing, so saving in Bob's own folder {} for now", js::string(cfg.get("saveDir")), js::string(cfg.get("painterDir")))
    } else if js::truthy(cfg.get("saveDir")) {
        js::string(cfg.get("painterDir"))
    } else {
        format!("Bob's own folder (Made by Bob), {}", or("/painterDir", "inn\\painter"))
    };
    let always = crate::status::brain_mode(cfg) == "always";
    [
        format!("Web search: {}", on_off(t("/webSearch"))),
        format!("Learn how-tos: {}", on_off(nf("/howtos"))),
        format!("Edit his own messages: {}", on_off(super::quick::edit_own_on(cfg))),
        format!("Try again, Edit and Delete: {}", on_off(nf("/chatRedo"))),
        format!("Reply between steps: {}", on_off(nf("/answerMidJob"))),
        format!("Stop and wait words: {}", on_off(nf("/stopWords"))),
        format!("Thinking bubble: {}", on_off(nf("/thinkBubble"))),
        format!("Funny status line: {}", on_off(nf("/statusJokes"))),
        format!("Patches tells the steps: {}", on_off(nf("/patchesSteps"))),
        format!("GUPPI's notes in the chat: {}", on_off(nf("/guppiNotes"))),
        format!("Quick brain sees the job: {}", on_off(cfg.get("quickSeesJob") != Some(&Value::Bool(false)))),
        format!(
            "Engine extras (Speed & memory): Reading speed: {}; MTP for everyday brains: {}; Lock brain memory: {}; GUPPI fits his working memory to the card: {}; Hot experts on the card: {}{hot_gb}; Prompt-lookup decoding: {}; Preload the next brain: {}; Laptop mode: {}; Auto-test a new GPU: {}; Speed history: {}; Engine update notes (Engines): {}; Chat memory type picked for {mem_types} brain(s), the rest Standard",
            or("/readingSpeed", "normal"),
            on_off(nf("/turboEveryday")),
            on_off(t("/lockBrainMemory")),
            on_off(t("/smallStepFit")),
            on_off(t("/hotExperts")),
            on_off(t("/copyGuess")),
            on_off(t("/preloadNext")),
            on_off(t("/laptopMode")),
            on_off(t("/newCardTest")),
            on_off(t("/speedLog")),
            on_off(t("/engineNotes"))
        ),
        harness_now(cfg),
        format!(
            "Quick notes: {} (Auto notes: {}); Read and search documents: {} (Semantic document search: {}); Documents in the side panel: {}; Export and import chats: {}; Render maths: {}; Keyboard shortcuts: {}; Saved prompts with /: {}; Code sandbox: {}; Assistant presets: {} ({} saved); 3D parts: {}; Pictures to 3D models: {}",
            on_off(t("/quickNotes")),
            on_off(t("/smartNotes")),
            on_off(t("/docTools")),
            on_off(t("/docMeaning")),
            on_off(t("/docView")),
            on_off(t("/chatFiles")),
            on_off(t("/mathView")),
            on_off(t("/shortcuts")),
            on_off(t("/promptMenu")),
            on_off(t("/sandboxCode")),
            on_off(t("/chatPresets")),
            count(cfg.get("presetList").filter(|v| js::truthy(Some(v)))),
            on_off(t("/parts3d")),
            on_off(t("/model3d"))
        ),
        format!(
            "Text size: {}%; Readable font: {}; Today card: {}{}; Focus timer: {}; Receipt tracker: {}; What's new after updates: {}; Tray icon dot: {}; Users: {}",
            or("/textSize", "100"),
            on_off(t("/readableFont")),
            on_off(t("/todayCard")),
            if js::truthy(cfg.get("todayPlace")) { " (weather for the place typed)" } else { "" },
            on_off(t("/focusTimer")),
            on_off(t("/receipts")),
            on_off(t("/updateTour")),
            on_off(t("/trayDot")),
            on_off(t("/profilesOn"))
        ),
        format!("Live document index: {}; Cite page and line: {}; Search notes apps: {} folder(s); Sunday digest: {}", on_off(t("/docFresh")), on_off(t("/docPlaces")), count(cfg.get("notesFolders").filter(|v| js::truthy(Some(v)))), on_off(t("/weeklyDigest"))),
        format!("Memory sources: {}; Expiring memories: {}; Per-project memories: {}", on_off(t("/memorySources")), on_off(t("/memoryExpiry")), on_off(t("/memoryWhere"))),
        more_tools_line(cfg),
        format!("Time zone: {} ({}; shown in Settings, This replicant matrix, read-only)", or("/timeZone", "not read yet"), if js::truthy(cfg.get("timeZoneSet")) { "set by hand in config.json" } else { "read from this computer's clock" }),
        format!("Work on repositories: {} (his own app first, then {} of yours); Other Bobs help: {}", on_off(t("/selfWork/enabled")), count(cfg.pointer("/selfWork/repos").filter(|v| js::truthy(Some(v)))), on_off(t("/selfWork/helpers"))),
        format!("Session: {}; Auto session: {}; 🎮 Gaming button (chat page): {}", js::string_or_empty(crate::status::current_session(cfg).get("label")), on_off(nf("/autoSession")), on_off(t("/gamingLock"))),
        format!("Free memory when Bob is idle: {}", on_off(!always)),
        format!("One brain: {}; Effort on one brain: {}", on_off(t("/oneBrain")), on_off(t("/soloEffort"))),
        format!("Launch at start-up: {}", on_off(t("/autostart"))),
        format!("Minimise to tray: {}; Use Bob's look as his icon: {}; Window buttons on Bob's bar: {}", on_off(nf("/tray")), on_off(t("/lookIcon")), on_off(nf("/ownBar"))),
        format!("Check for updates at start: {}", on_off(t("/updates/autoCheck"))),
        format!("Auto-update engines: {}", on_off(nf("/engineUpdates/auto"))),
        format!("Plan before big jobs: {}", on_off(t("/planFirst"))),
        format!("Jobs (Settings, Jobs): {}{time_limit}", if jobs.is_empty() { "all off".to_string() } else { jobs.join(", ") }),
        format!("Resume jobs after restart: {}; Carry on unfinished downloads when Bob starts: {}", on_off(t("/resumeJobs")), on_off(t("/downloads/resumeOnStart") || t("/resumeJobs"))),
        format!("Bob's engine: {}", if cfg.get("engine").and_then(Value::as_str) == Some("ollama") { "Ollama" } else { "Brain Engine, Bob's own" }),
        format!("Voice: {}", or("/tts/provider", "Windows voice")),
        format!("Hands: {hands}{}", if hands_on { format!("; Work without asking {}", on_off(h["free"] == true)) } else { String::new() }),
        format!("Housekeeping: {}", on_off(t("/housekeeping/enabled"))),
        format!("Check-ins: {}", checkins_now(cfg)),
        format!(
            "🎲 Adventure (menu page, nothing runs until a game is started): Game master brain: {}; Who plays the other Bobs: {}; Table extras (ticked on the start card): {extras}; Table rules (ticked on the start card): {rules}; How hard: {hard}",
            if adv["gm"] == "main" { "Main Brain" } else { "Biggest brain" },
            if adv["players"] == "gm" { "The game master brain" } else { "Their own Bob when reachable" }
        ),
        format!(
            "🧩 Games (menu page, nothing runs until a game is started): Games brain: {}; How often Bob chips in: {games_talk}; Keep an unfinished game: {}; Kid mode: {}",
            if cfg.pointer("/games/brain").and_then(Value::as_str) == Some("main") { "Main Brain" } else { "Quick brain" },
            if t("/games/keep") { "On" } else { "Off" },
            if t("/games/kid") { "On" } else { "Off" }
        ),
        format!("ComfyUI: {}", on_off(t("/workshop/enabled"))),
        format!("Cloud helpers on: {}", if cloud.is_empty() { "none".to_string() } else { cloud.join(", ") }),
        format!("Quick answers on CPU: {}", on_off(t("/quickOnCpu"))),
        format!("Chat while busy: {}", on_off(nf("/chatWhileBusy"))),
        format!("Reviewer beside main brain: {}", on_off(t("/mootBeside"))),
        format!("Review by my other Bobs: {}", on_off(t("/netReview"))),
        format!("Gaming session: graphics card: {gaming}"),
        format!("House style (Settings): {}", house_style_now(cfg)),
        format!("Projects (Settings): {}{}", if projects.is_empty() { "none".to_string() } else { projects.join(", ") }, if js::truthy(cfg.get("defaultProject")) { format!("; main project {}", js::string(cfg.get("defaultProject"))) } else { String::new() }),
        format!("Save folder (Settings): {save}"),
        format!("Speed for this replicant matrix: Warm up while typing {}, Games first {}, Fit pictures to my GPU {}", on_off(t("/readyWhileTyping")), on_off(t("/gamesFirst")), on_off(t("/pictureFit"))),
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Node's own settingsNow and bobHelp on a set of settings (tests/golden/bob-help.json, from
    /// tests/prompts/gen-bob-help.mjs), line for line.
    #[test]
    fn matches_node() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join("bob-help.json");
        let g: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap().replace("\r\n", "\n")).unwrap();
        let mut n = 0;
        for c in g["settings"].as_array().unwrap() {
            // Bob's defaults for the switches Lightsmith turns on when unset (quick.rs; Learn how-tos, howtos.rs on).
            let mut cfg = c["cfg"].clone();
            if let Some(o) = cfg.as_object_mut() {
                o.entry("editOwn").or_insert(serde_json::json!(false));
                o.entry("quickSeesJob").or_insert(serde_json::json!(false));
                o.entry("guestChat").or_insert(serde_json::json!(false));
            }
            bob_more_tools(&mut cfg);
            let want = if c["cfg"].get("howtos").is_none() { crate::agent::house::howtos_on(c["now"].as_str().unwrap()) } else { c["now"].as_str().unwrap().to_string() };
            let (want, got) = (want.as_str(), settings_now(&cfg));
            for (i, (w, o)) in want.lines().zip(got.lines()).enumerate() {
                assert_eq!(w, o, "settings {n}, line {i}");
            }
            assert_eq!(want, got, "settings {n}");
            n += 1;
        }
        for c in g["help"].as_array().unwrap() {
            let mut cfg = c["cfg"].clone();
            if let Some(o) = cfg.as_object_mut() {
                o.entry("editOwn").or_insert(serde_json::json!(false));
                o.entry("quickSeesJob").or_insert(serde_json::json!(false));
                o.entry("guestChat").or_insert(serde_json::json!(false));
            }
            bob_more_tools(&mut cfg);
            let want = if c["cfg"].get("howtos").is_none() { crate::agent::house::howtos_on(c["answer"].as_str().unwrap()) } else { c["answer"].as_str().unwrap().to_string() };
            assert_eq!(want, bob_help(&cfg, c["topic"].as_str().unwrap()), "topic {}", c["topic"]);
            n += 1;
        }
        assert!(n > 10);
    }

    #[test]
    fn fade_words_as_node() {
        assert_eq!(fade_words(60.0), "1 hour");
        assert_eq!(fade_words(90.0), "1 hour 30 min");
        assert_eq!(fade_words(10080.0), "1 week");
        assert_eq!(fade_words(43200.0), "30 days");
        assert_eq!(fade_words(5.0), "5 min");
    }
}
