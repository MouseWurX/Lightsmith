// Group "harness": the harness switches and what they keep on this computer, as Bob's src/harness-routes.js answers
// them (with harness.js, crash-catch.js, quiet-hours.js, chat-places.js, weekly.js and guest-chat.js):
//   GET  /api/harness                   the switches, the Settings undo list, chat places used, quiet now, crash count
//   POST /api/harness { patch }         change switches (harness keys only)
//   POST /api/harness/show              the ask box's Open in Bob (the window's own business: answered ok)
//   POST /api/harness/clear { what }    'undo' | 'weekly' | 'places' | 'crashes'
//   GET  /api/crash                     what the chat offers at start (reports, Safe start)
//   GET  /api/crash/report?id=          one report's text
//   POST /api/crash { seen } | { remove } | { safeStart: 'go' | 'back' | 'no' }
//   GET  /api/quiet                     quiet hours now
//   POST /api/guest { start: true } | { end: id }
// GET /api/weekly and POST /api/settings-undo were ported before (everyday.rs, settings_undo.rs).
//
// The run marker (running.json) is crash-catch.js startRun and endRun: bob-core calls `start` when it runs this group
// and `end` when it stops. Until then (or while Node runs), the streak is worked out from the marker as Node's start
// would have left it. Changing anything works only on this computer; reading works from a paired phone too.

use crate::config::Settings;
use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// harness.js HARNESS_KEYS: the settings POST /api/harness may change.
pub const HARNESS_KEYS: &[&str] = &["crashCatcher", "safeStart", "settingsUndo", "weeklyReport", "quietHours", "globalAsk", "chatPlaces", "contextNoReload", "quickFollowUps", "tryFromHere", "pinMessages", "guestChat", "fadeChat", "amnesiaOffer", "amnesiaMade", "amnesiaAutoOff"];
const ASK_KEYS: &[(&str, &str)] = &[("CommandOrControl+Shift+Space", "Ctrl+Shift+Space"), ("CommandOrControl+Space", "Ctrl+Space"), ("CommandOrControl+Alt+B", "Ctrl+Alt+B"), ("Alt+Shift+B", "Alt+Shift+B")];
/// fade-chat.js FADE_PICKS and amnesia.js AMNESIA_AUTO.
const FADE_PICKS: &[(u32, &str)] = &[(5, "5 min"), (30, "30 min"), (60, "1 hour"), (1440, "1 day"), (10080, "1 week"), (43200, "30 days")];
const AMNESIA_AUTO: &[(u32, &str)] = &[(0, "Never"), (60, "1 hour"), (240, "4 hours"), (1440, "1 day")];

fn data(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "dataDir")))
}

/// harness-routes.js read(): a body that isn't JSON counts as {}.
fn body(c: &Call) -> Value {
    match &c.body {
        Some(v @ Value::Object(_)) => v.clone(),
        _ => json!({}),
    }
}

fn only_here() -> Reply {
    Reply::err(403, "Only on this replicant matrix itself.")
}

fn log(cfg: &Value, kind: &str, text: &str) {
    crate::logbook::log(cfg, kind, text);
}

/// JSON.stringify(v, null, 2) through a .tmp file and a rename (crash-catch.js writeJson).
fn write_json(f: &Path, v: &Value) -> std::io::Result<()> {
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = PathBuf::from(format!("{}.tmp", f.to_string_lossy()));
    std::fs::write(&tmp, crate::saving::spaced(v, 2))?;
    std::fs::rename(&tmp, f)
}

/// readJson with a byte-order mark taken off; `None` when missing or not JSON.
fn read_json(f: &Path) -> Option<Value> {
    let t = std::fs::read_to_string(f).ok()?;
    let mut v: Value = serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()?;
    js::normalize(&mut v);
    Some(v)
}

// ---------------------------------------------------------------- harness.js

/// Bob's settings with the global shortcut's key put back: "key" is a secret field name, so cfg leaves it out
/// (config.rs drop_secrets), while Node holds the shortcut as saved.
pub fn full_cfg(b: &Brain) -> Value {
    let mut cfg = b.cfg();
    let s = Settings::open(&b.home, &b.machine);
    if let (Some(Value::Object(g)), Some(Value::String(k))) = (cfg.get("globalAsk").cloned(), s.saved().get("globalAsk").and_then(|g| g.get("key"))) {
        let mut g = g.clone();
        let k = if crate::secret_box::is_locked(k) { b.locked_box().open(k) } else { k.clone() };
        g.insert("key".into(), json!(k));
        cfg["globalAsk"] = Value::Object(g);
    }
    cfg
}

/// harnessView: what the Settings panels show.
pub fn harness_view(cfg: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for k in HARNESS_KEYS {
        out.insert((*k).into(), crate::config::clean_harness(k, cfg.get(*k)));
    }
    out.insert("askKeys".into(), ASK_KEYS.iter().map(|(key, label)| json!({ "key": key, "label": label })).collect());
    out.insert("fadePicks".into(), FADE_PICKS.iter().map(|(minutes, label)| json!({ "minutes": minutes, "label": label })).collect());
    out.insert("amnesiaAuto".into(), AMNESIA_AUTO.iter().map(|(minutes, label)| json!({ "minutes": minutes, "label": label })).collect());
    out
}

/// quiet-hours.js quietView.
pub fn quiet_view(b: &Brain, cfg: &Value) -> Value {
    let q = crate::config::clean_harness("quietHours", cfg.get("quietHours"));
    json!({ "on": q["on"], "from": q["from"], "to": q["to"], "quiet": crate::routine_run::is_quiet(&b.machine, cfg, js::now_ms() as i64) })
}

// ---------------------------------------------------------------- chat-places.js

pub fn places_dir(cfg: &Value) -> PathBuf {
    data(cfg).join("chat-places")
}

fn place_name(f: &str) -> bool {
    f.strip_prefix("place-").and_then(|r| r.strip_suffix(".bin")).is_some_and(|m| !m.is_empty() && m.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')))
}

/// placesUsed: how many saved readings and their bytes.
pub fn places_used(cfg: &Value) -> Value {
    let dir = places_dir(cfg);
    let Ok(rd) = std::fs::read_dir(&dir) else { return json!({ "count": 0, "bytes": 0 }) };
    let (mut count, mut bytes) = (0u64, 0u64);
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if place_name(&name) {
            count += 1;
            bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    json!({ "count": count, "bytes": bytes })
}

pub fn clear_places(cfg: &Value) {
    let _ = std::fs::remove_dir_all(places_dir(cfg));
}

// ---------------------------------------------------------------- crash-catch.js

pub fn reports_dir(cfg: &Value) -> PathBuf {
    data(cfg).join("crash-reports")
}
fn running_file(cfg: &Value) -> PathBuf {
    data(cfg).join("running.json")
}
fn before_safe_file(cfg: &Value) -> PathBuf {
    data(cfg).join("before-safe-start.json")
}
const MAX_REPORTS: usize = 10;
const STREAK_FOR_SAFE: f64 = 2.0;

/// Every opt-in switch Safe start turns off (crash-catch.js OPT_IN), and the ones kept inside a group (OPT_IN_GROUPS:
/// the part that switches it, and its off value).
const OPT_IN: &[&str] = &[
    "smartNotes", "toolLearning", "quickNotes", "docTools", "docView", "sandboxCode", "parts3d", "model3d", "planFirst", "oneBrain", "soloEffort", "allTools", "quickOnCpu", "mootBeside", "resumeJobs", "readyWhileTyping", "gamesFirst", "pictureFit", "webSearch", "howtos", "memoryRecall", "brainCtxOn", "brainCtxStretch", "naughtyList", "quantPicker", "catalogUpdates", "hfGated", "labForgeStart", "labConsole", "labLessons", "netReview", "editOwn", "quickSeesJob", "docMeaning", "chatPresets", "chatFiles", "mathView", "shortcuts", "promptMenu", "weeklyReport", "chatPlaces", "contextNoReload", "quickFollowUps", "tryFromHere", "pinMessages", "guestChat", "amnesiaOffer",
];
const OPT_IN_GROUPS: &[(&str, &str)] = &[("hands", "enabled"), ("checkins", "enabled"), ("quietHours", "on"), ("globalAsk", "on"), ("fadeChat", "on")];

/// A report id as crash-catch.js cleanId takes it: /^crash-[\w-]{1,60}$/.
fn clean_id(id: &str) -> Option<&str> {
    let rest = id.strip_prefix("crash-")?;
    ((1..=60).contains(&rest.len()) && rest.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')).then_some(id)
}

fn report_file_name(f: &str) -> bool {
    f.strip_prefix("crash-").and_then(|r| r.strip_suffix(".txt")).is_some_and(|m| !m.is_empty() && m.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'))
}

fn seen_list(cfg: &Value) -> Vec<String> {
    match read_json(&reports_dir(cfg).join("seen.json")) {
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        _ => vec![],
    }
}

/// listReports: newest first, each with its second line (what happened) and whether it was seen.
pub fn list_reports(cfg: &Value) -> Vec<Value> {
    let dir = reports_dir(cfg);
    let mut names: Vec<String> = std::fs::read_dir(&dir).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| report_file_name(f)).collect()).unwrap_or_default();
    names.sort();
    names.reverse();
    let seen = seen_list(cfg);
    names
        .iter()
        .map(|f| {
            let id = &f[..f.len() - 4];
            let first = std::fs::read_to_string(dir.join(f)).map(|t| t.replace("\r\n", "\n").split('\n').nth(1).unwrap_or("").to_string()).unwrap_or_default();
            json!({ "id": id, "summary": first, "seen": seen.iter().any(|s| s == id) })
        })
        .collect()
}

pub fn read_report(cfg: &Value, id: &str) -> Option<String> {
    let id = clean_id(id)?;
    std::fs::read_to_string(reports_dir(cfg).join(format!("{id}.txt"))).ok()
}

fn delete_report(cfg: &Value, id: &str) {
    if let Some(id) = clean_id(id) {
        let _ = std::fs::remove_file(reports_dir(cfg).join(format!("{id}.txt")));
    }
}

/// markSeen: only reports still there stay on the seen list (written each time, as Node does).
pub fn mark_seen(cfg: &Value, ids: &[String]) {
    let all: Vec<String> = list_reports(cfg).iter().filter_map(|r| r["id"].as_str().map(String::from)).collect();
    let mut seen: Vec<String> = Vec::new();
    for x in seen_list(cfg).into_iter().chain(ids.iter().cloned()) {
        if all.contains(&x) && !seen.contains(&x) {
            seen.push(x);
        }
    }
    let _ = write_json(&reports_dir(cfg).join("seen.json"), &json!(seen));
}

/// makeReport, short and with no chat words. `system` names the system as Node's os.type() and os.release() would.
pub fn make_report(kind: &str, when_ms: f64, version: &str, started: &str, log_text: &str, home: &str, system: &str, ram_gb: u64) -> String {
    let head = if kind == "engine" { "The engine stopped by itself.".to_string() } else { format!("Bob didn't close properly last time{}.", if started.is_empty() { String::new() } else { format!(" (that run started {started})") }) };
    let lines = safe_log_lines(log_text, 40, home);
    let mut out = vec![format!("Bob crash report, {}", js::iso_time(when_ms)), head, String::new(), format!("Lightsmith {} · {system} · {ram_gb} GB RAM", if version.is_empty() { "?" } else { version }), String::new(), "The logbook's last lines (chat, notes and memory lines left out):".into()];
    if lines.is_empty() {
        out.push("(none)".into());
    } else {
        out.extend(lines);
    }
    out.push(String::new());
    out.push("No chat words are in this report. It stays on this replicant matrix unless you share it yourself.".into());
    out.join("\n") + "\n"
}

/// safeLogLines: the last logbook lines, minus every kind that can carry someone's words, with the home folder as ~.
pub fn safe_log_lines(text: &str, n: usize, home: &str) -> Vec<String> {
    const PRIVATE: &[&str] = &["chat", "note", "notes", "memory", "reminder", "howto", "howtos", "topic", "topics", "remember", "ask", "guest", "telegram", "discord"];
    let keep: Vec<String> = text
        .replace("\r\n", "\n")
        .split('\n')
        .filter(|l| l.starts_with("- "))
        .filter(|l| {
            let kind = l.split(" | ").nth(1).map(js::trim).unwrap_or("");
            !kind.is_empty() && !PRIVATE.contains(&kind.to_lowercase().as_str())
        })
        .map(String::from)
        .collect();
    keep[keep.len().saturating_sub(n)..].iter().map(|l| if home.is_empty() { l.clone() } else { l.split(home).collect::<Vec<_>>().join("~") }).collect()
}

/// What the last run left behind, as startRun returns it (and Safe start's "done" for this run).
#[derive(Clone, Default)]
struct RunState {
    streak: f64,
    safe_done: bool,
}

fn states() -> &'static Mutex<HashMap<PathBuf, RunState>> {
    static S: std::sync::OnceLock<Mutex<HashMap<PathBuf, RunState>>> = std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

/// startRun's reading of the marker: an unclean end adds one to the streak.
fn streak_after(was: Option<&Value>) -> (bool, f64, String, String) {
    let crashed = was.is_some_and(|w| truthy(w.get("running")));
    let streak = if crashed { js::number(was.and_then(|w| w.get("streak"))).max(0.0).max(0.0) + 1.0 } else { 0.0 };
    let streak = if streak.is_nan() { 1.0 } else { streak };
    let s = |k: &str| was.and_then(|w| w.get(k)).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
    (crashed, streak, s("started"), s("version"))
}

fn run_state(cfg: &Value) -> RunState {
    let key = data(cfg);
    let mut all = states().lock().unwrap();
    all.entry(key).or_insert_with(|| RunState { streak: streak_after(read_json(&running_file(cfg)).as_ref()).1, safe_done: false }).clone()
}

/// crash-catch.js watchRuns at the brain's start: the marker, and a report for an unclean end (Catch crashes on).
pub fn start(b: &Brain) {
    let cfg = b.cfg();
    let was = read_json(&running_file(&cfg));
    let (crashed, streak, started, version) = streak_after(was.as_ref());
    let now = js::now_ms();
    let mine = crate::status::VERSION.to_string();
    let _ = write_json(&running_file(&cfg), &json!({ "running": true, "started": js::iso_time(now), "version": mine, "pid": std::process::id(), "streak": js::num(streak) }));
    states().lock().unwrap().insert(data(&cfg), RunState { streak, safe_done: false });
    if crashed && js::is_true(cfg.get("crashCatcher")) {
        let log_text = crate::logbook::book(&cfg).and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let system = format!("{} {}", b.machine.platform, b.machine.arch);
        let ram = b.machine.total_mem.map(|m| (m as f64 / 1e9).round() as u64).unwrap_or(0);
        let text = make_report("bob", now, if version.is_empty() { &mine } else { &version }, &started, &log_text, &b.machine.home_dir.to_string_lossy(), &system, ram);
        save_report(&cfg, &text, now);
    }
}

/// endRun: a normal quit, so the streak starts again.
pub fn end(b: &Brain) {
    let cfg = b.cfg();
    if js::is_true(read_json(&running_file(&cfg)).as_ref().and_then(|v| v.get("running"))) {
        let _ = write_json(&running_file(&cfg), &json!({ "running": false, "ended": js::iso_time(js::now_ms()), "streak": 0 }));
    }
}

/// saveReport: only the newest few are kept.
pub fn save_report(cfg: &Value, text: &str, now: f64) -> Option<String> {
    let dir = reports_dir(cfg);
    std::fs::create_dir_all(&dir).ok()?;
    let id = format!("crash-{}", js::iso_time(now).replace([':', '.'], "-"));
    std::fs::write(dir.join(format!("{id}.txt")), text).ok()?;
    for r in list_reports(cfg).iter().skip(MAX_REPORTS) {
        let _ = std::fs::remove_file(dir.join(format!("{}.txt", js::string_or_empty(r.get("id")))));
    }
    Some(id)
}

/// safeStartPlan: only the switches that are on now. (patch, before).
fn safe_start_plan(cfg: &Value) -> (Map<String, Value>, Map<String, Value>) {
    let (mut patch, mut before) = (Map::new(), Map::new());
    for k in OPT_IN {
        if cfg.get(*k) == Some(&Value::Bool(true)) {
            patch.insert((*k).into(), json!(false));
            before.insert((*k).into(), json!(true));
        }
    }
    for (k, part) in OPT_IN_GROUPS {
        if let Some(Value::Object(v)) = cfg.get(*k) {
            if truthy(v.get(*part)) && v.get(*part) != Some(&Value::Bool(false)) {
                let mut off = v.clone();
                off.insert((*part).into(), json!(false));
                patch.insert((*k).into(), Value::Object(off));
                before.insert((*k).into(), Value::Object(v.clone()));
            }
        }
    }
    (patch, before)
}

/// crashOffer: reports while Catch crashes is on; the Safe start card only with its own switch on, a streak of two and
/// something on to switch off.
fn crash_offer(cfg: &Value) -> Map<String, Value> {
    let st = run_state(cfg);
    let reports: Vec<Value> = if js::is_true(cfg.get("crashCatcher")) { list_reports(cfg).into_iter().filter(|r| r["seen"] != true).collect() } else { vec![] };
    let safe = if js::is_true(cfg.get("safeStart")) && st.streak >= STREAK_FOR_SAFE && !st.safe_done { safe_start_plan(cfg).0.len() } else { 0 };
    let mut o = Map::new();
    o.insert("reports".into(), json!(reports));
    o.insert("streak".into(), js::num(st.streak));
    o.insert("safeStart".into(), if safe > 0 { json!({ "count": safe }) } else { Value::Null });
    o.insert("canPutBack".into(), json!(read_json(&before_safe_file(cfg)).is_some_and(|v| truthy(Some(&v)))));
    o
}

fn set_safe_done(cfg: &Value) {
    run_state(cfg);
    if let Some(s) = states().lock().unwrap().get_mut(&data(cfg)) {
        s.safe_done = true;
    }
}

// ---------------------------------------------------------------- the routes

fn harness_answer(cfg: &Value, b: &Brain, with_view: bool) -> Value {
    let mut o = if with_view { harness_view(cfg) } else { Map::new() };
    if !with_view {
        o.insert("ok".into(), json!(true));
    }
    o.insert("undo".into(), crate::settings_undo::undo_view(cfg));
    o.insert("places".into(), places_used(cfg));
    if with_view {
        o.insert("quiet".into(), quiet_view(b, cfg));
    }
    o.insert("crashes".into(), json!(list_reports(cfg).len()));
    Value::Object(o)
}

/// GET /api/harness.
pub fn get_harness(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(harness_answer(&full_cfg(b), b, true))
}

/// POST /api/harness { patch }: harness keys only, saved as Settings saves them.
pub fn post_harness(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return only_here();
    }
    let body = body(c);
    let mut patch = Map::new();
    if let Some(Value::Object(p)) = body.get("patch") {
        for k in HARNESS_KEYS {
            if let Some(v) = p.get(*k) {
                patch.insert((*k).into(), v.clone());
            }
        }
    }
    if patch.is_empty() {
        return Reply::err(400, "Nothing to change.");
    }
    let mut s = Settings::open(&b.home, &b.machine);
    if let Err(e) = s.save(&Value::Object(patch.clone())) {
        return Reply::err(500, &e.to_string());
    }
    let keys: Vec<&str> = patch.keys().map(String::as_str).collect();
    log(&s.cfg, "settings", &format!("{}: changed (your click)", keys.join(", ")));
    // globalAsk: the window's global shortcut is the app shell's to apply.
    if patch.get("chatPlaces") == Some(&Value::Bool(false)) {
        clear_places(&s.cfg); // their saved readings go; they can be a few GB
    }
    Reply::ok(harness_answer(&full_cfg(b), b, true))
}

/// POST /api/harness/show: the ask box's Open in Bob. Showing the window is the app shell's job.
pub fn post_show(_b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return only_here();
    }
    Reply::ok(json!({ "ok": true }))
}

/// POST /api/harness/clear { what }.
pub fn post_clear(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return only_here();
    }
    let cfg = b.cfg();
    let what = body(c).get("what").cloned().unwrap_or(Value::Null);
    let what = what.as_str().unwrap_or("");
    match what {
        "undo" => {
            let _ = std::fs::remove_file(crate::settings_undo::undo_file(&cfg));
        }
        "weekly" => {
            let _ = std::fs::remove_file(data(&cfg).join("weekly.json"));
        }
        "places" => clear_places(&cfg),
        "crashes" => {
            let _ = std::fs::remove_dir_all(reports_dir(&cfg));
        }
        _ => return Reply::err(400, "Clear what?"),
    }
    log(&cfg, "settings", &format!("cleared: {what}"));
    Reply::ok(harness_answer(&cfg, b, false))
}

/// GET /api/crash.
pub fn get_crash(b: &Brain, _c: &Call) -> Reply {
    let cfg = full_cfg(b);
    let mut o = crash_offer(&cfg);
    o.insert("all".into(), json!(list_reports(&cfg)));
    Reply::ok(Value::Object(o))
}

/// GET /api/crash/report?id=: one report's text, which counts as seen.
pub fn get_report(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let id = c.q("id").unwrap_or("").to_string();
    match read_report(&cfg, &id) {
        None => Reply::err(404, "That report is gone."),
        Some(t) => {
            mark_seen(&cfg, &[id]);
            Reply::ok(json!({ "text": t }))
        }
    }
}

/// POST /api/crash { seen } | { remove } | { safeStart }.
pub fn post_crash(b: &Brain, c: &Call) -> Reply {
    let body = body(c);
    let cfg = full_cfg(b);
    if truthy(body.get("seen")) {
        let ids: Vec<String> = js::concat_list(body.get("seen")).iter().map(|v| js::string(Some(v))).take(20).collect();
        mark_seen(&cfg, &ids);
        return Reply::ok(Value::Object(crash_offer(&cfg)));
    }
    if !c.local {
        return only_here();
    }
    if truthy(body.get("remove")) {
        delete_report(&cfg, &js::string(body.get("remove")));
        let mut o = crash_offer(&cfg);
        o.insert("all".into(), json!(list_reports(&cfg)));
        return Reply::ok(Value::Object(o));
    }
    match body.get("safeStart").and_then(Value::as_str) {
        Some("go") => {
            let (patch, before) = safe_start_plan(&cfg);
            let count = patch.len();
            let mut r = json!({ "ok": true, "count": count });
            if count > 0 {
                if let Err(e) = write_json(&before_safe_file(&cfg), &json!({ "at": js::iso_time(js::now_ms()), "before": before })) {
                    return Reply::err(500, &e.to_string());
                }
                let mut s = Settings::open(&b.home, &b.machine);
                if let Err(e) = s.save(&Value::Object(patch.clone())) {
                    return Reply::err(500, &e.to_string());
                }
                r["keys"] = json!(patch.keys().collect::<Vec<_>>());
            }
            set_safe_done(&cfg);
            log(&cfg, "settings", &format!("safe start: {count} opt-in switch{} off (your click)", if count == 1 { "" } else { "es" }));
            Reply::ok(r)
        }
        Some("back") => {
            let saved = read_json(&before_safe_file(&cfg));
            let before = saved.as_ref().and_then(|s| s.get("before")).and_then(Value::as_object).filter(|o| !o.is_empty()).cloned();
            let mut r = json!({ "ok": true, "count": 0 });
            if let Some(before) = before {
                let mut s = Settings::open(&b.home, &b.machine);
                if let Err(e) = s.replace(&Value::Object(before.clone())) {
                    return Reply::err(500, &e.to_string());
                }
                let _ = std::fs::remove_file(before_safe_file(&cfg));
                r["count"] = json!(before.len());
                r["keys"] = json!(before.keys().collect::<Vec<_>>());
            }
            let count = r["count"].as_u64().unwrap_or(0);
            log(&cfg, "settings", &format!("safe start: {count} switch{} put back (your click)", if count == 1 { "" } else { "es" }));
            Reply::ok(r)
        }
        Some("no") => {
            set_safe_done(&cfg);
            Reply::ok(json!({ "ok": true }))
        }
        _ => Reply::err(400, "Nothing to do."),
    }
}

/// GET /api/quiet: what the chat page asks once a minute.
pub fn get_quiet(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(quiet_view(b, &b.cfg()))
}

/// POST /api/guest { start: true } | { end: id }: a guest chat's id (nothing from it is saved), or its end.
pub fn post_guest(b: &Brain, c: &Call) -> Reply {
    let body = body(c);
    if truthy(body.get("end")) {
        // A guest chat lives only in the chat desk's memory (live.rs GuestChat).
        if let Some(d) = b.agent.get() {
            d.forget_guest(&js::string(body.get("end")));
        }
        return Reply::ok(json!({ "ok": true }));
    }
    let cfg = b.cfg();
    if crate::config::clean_harness("guestChat", cfg.get("guestChat")) != json!(true) {
        return Reply::err(409, "Guest chats are off. Switch them on in Settings, How Bob works, 💬 Chat extras.");
    }
    const ABC: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut t = js::now_ms() as u64;
    let mut stamp = Vec::new();
    while t > 0 {
        stamp.push(ABC[(t % 36) as usize]);
        t /= 36;
    }
    stamp.reverse();
    let tail: String = crate::agent::live::random_bytes(4).iter().map(|x| ABC[(*x as usize) % 36] as char).collect();
    log(&cfg, "chats", "a guest chat started (nothing from it is saved)");
    Reply::ok(json!({ "id": format!("guest-{}{tail}", String::from_utf8_lossy(&stamp)) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ls-harness-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reports_list_newest_first_and_seen_keeps_only_what_is_there() {
        let d = dir("reports");
        let cfg = json!({ "dataDir": d.to_string_lossy(), "crashCatcher": true });
        let r = reports_dir(&cfg);
        std::fs::create_dir_all(&r).unwrap();
        std::fs::write(r.join("crash-2026-01-01T00-00-00-000Z.txt"), "Bob crash report\r\nOld one.\r\n").unwrap();
        std::fs::write(r.join("crash-2026-02-01T00-00-00-000Z.txt"), "Bob crash report\nNew one.\n").unwrap();
        std::fs::write(r.join("notes.txt"), "not a report").unwrap();
        let l = list_reports(&cfg);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0]["summary"], "New one.");
        assert_eq!(l[1]["summary"], "Old one.");
        mark_seen(&cfg, &["crash-2026-02-01T00-00-00-000Z".into(), "crash-gone".into()]);
        assert_eq!(seen_list(&cfg), ["crash-2026-02-01T00-00-00-000Z"]);
        assert_eq!(crash_offer(&cfg)["reports"].as_array().unwrap().len(), 1);
        assert!(read_report(&cfg, "../x").is_none());
        delete_report(&cfg, "crash-2026-01-01T00-00-00-000Z");
        assert_eq!(list_reports(&cfg).len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn safe_start_turns_off_only_what_is_on() {
        let cfg = json!({ "webSearch": true, "docTools": false, "checkins": { "enabled": true, "how": "daily" }, "quietHours": { "on": false } });
        let (patch, before) = safe_start_plan(&cfg);
        assert_eq!(Value::Object(patch), json!({ "webSearch": false, "checkins": { "enabled": false, "how": "daily" } }));
        assert_eq!(Value::Object(before), json!({ "webSearch": true, "checkins": { "enabled": true, "how": "daily" } }));
    }

    #[test]
    fn the_streak_counts_unclean_ends() {
        assert_eq!(streak_after(None).1, 0.0);
        assert_eq!(streak_after(Some(&json!({ "running": false, "streak": 0 }))).1, 0.0);
        assert_eq!(streak_after(Some(&json!({ "running": true, "streak": 1, "started": "x" }))), (true, 2.0, "x".into(), String::new()));
    }

    #[test]
    fn log_lines_leave_out_private_kinds_and_the_home_folder() {
        let t = "# Logbook\n- 10:00 | chat | hello there\n- 10:01 | settings | saved /home/me/x\r\n- 10:02 | Notes | secret\n- 10:03 | engine | up\n";
        assert_eq!(safe_log_lines(t, 40, "/home/me"), ["- 10:01 | settings | saved ~/x", "- 10:03 | engine | up"]);
        assert_eq!(safe_log_lines(t, 1, ""), ["- 10:03 | engine | up"]);
    }

    #[test]
    fn incognito_chats_are_on_until_switched_off() {
        let d = dir("guest");
        let b = Brain::with_machine(crate::Home::new(d.join("config.json"), Some(d.join("home")), &json!({})), crate::config::Machine::test());
        assert_eq!(harness_view(&b.cfg())["guestChat"], true);
        assert_eq!(post_guest(&b, &Call::post("/api/guest", json!({ "start": true }))).status, 200);
        // A saved off stays off.
        assert_eq!(post_harness(&b, &Call::post("/api/harness", json!({ "patch": { "guestChat": false } }))).status, 200);
        assert_eq!(harness_view(&b.cfg())["guestChat"], false);
        assert_eq!(post_guest(&b, &Call::post("/api/guest", json!({ "start": true }))).status, 409);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn places_count_only_finished_readings() {
        let d = dir("places");
        let cfg = json!({ "dataDir": d.to_string_lossy() });
        let p = places_dir(&cfg);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("place-abc-model-4096.bin"), [0u8; 10]).unwrap();
        std::fs::write(p.join("tmp-place-abc-model-4096.bin"), [0u8; 5]).unwrap();
        assert_eq!(places_used(&cfg), json!({ "count": 1, "bytes": 10 }));
        clear_places(&cfg);
        assert_eq!(places_used(&cfg), json!({ "count": 0, "bytes": 0 }));
        let _ = std::fs::remove_dir_all(&d);
    }
}
