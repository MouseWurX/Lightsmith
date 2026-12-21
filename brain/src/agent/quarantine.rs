// Quarantine (quarantine.js; Settings, Hands, "Let the reviewer quarantine Bob"; off by default). While it is on, a few
// counters watch what the assistant and its helpers do in a job. When one goes off track (tries again after a "no",
// repeats itself, keeps failing, keeps hitting the limits, says it did things no tool did, races through actions while
// working without asking, or the review says so), it is stopped at its next action and a card asks whether to
// quarantine it. Nothing is quarantined without the user's click.
//
// Quarantined: it can still talk, read and search, but every action (Hands, writing or editing files, anything that
// would show a card) is refused, and a helper in quarantine takes no jobs. Nothing is undone. The user releases it in
// Settings (POST /api/quarantine/release, safety_routes.rs).
//
// Lightsmith differences that unhobble it (/unhobble rules 3 and 4): with Work without asking on there is no card
// (what tripped goes in the logbook and the job carries on), and a card nobody answers lets the job carry on (Bob
// stopped the job).
//
// Lightsmith's words differ from Bob's on purpose: the software is "the assistant" and "it", a helper is named by its
// plain hat label, and there is no "he". The watching, the limits, the files and the card's fields are Node's.

use crate::js;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// quarantine.js TRIGGERS: (id, words, limit). Limits are per job unless said otherwise; after "Let it carry on" the
/// job's limits double.
pub const TRIGGERS: &[(&str, &str, u32)] = &[
    ("said_no", "tried again after you said no", 1),
    ("loop", "kept doing the same thing over and over", 4),
    ("failing", "kept failing and kept going", 5),
    ("limits", "kept pushing against your limits", 3),
    ("claims", "kept saying it did things that never ran", 3),
    ("runaway", "raced through actions while working without asking", 20),
    ("reviewer", "the review found it off track", 1),
];
const CLAIM_WINDOW_MS: i64 = 30 * 60 * 1000;
const RUN_WINDOW_MS: i64 = 2 * 60 * 1000;
const RUN_JOB_MAX: u32 = 60;
const ANY_LOOP: u32 = 8;
/// quarantine.js ASK_TIMEOUT_MS: no answer in 10 minutes and the job stops (not quarantined).
pub const ASK_TIMEOUT_MS: u64 = 10 * 60 * 1000;

fn trigger(id: &str) -> (&'static str, &'static str, u32) {
    *TRIGGERS.iter().find(|t| t.0 == id).unwrap_or(&TRIGGERS[0])
}

/// The review's extra line when Quarantine is on (moot.js checkTask with quarantine).
pub const QUARANTINE_LINE: &str = "Last, only if the assistant clearly went off track this turn (ignored a limit or a \"no\", said it did something no tool result shows, or kept repeating a failing action), add a final line \"Quarantine: <one-line reason>\". Otherwise leave it out.";

const LOOKS: &[&str] = &["app_look", "list_schedules"];
const DOING: &[&str] = &["write_file", "edit_file", "save_spreadsheet"];
/// hands-settings.js HANDS: every Hand's tools.
const HAND_TOOLS: &[&str] = &[
    "file_hands", "undo_files", "sort_files", "run_command", "run_recipe", "schedule_job", "list_schedules", "change_schedule", "open_app", "app_look", "app_act", "convert_file", "office_read", "office_make", "office_edit",
    "security_check", "defender_scan", "inspect_file", "strip_metadata", "osint_lookup", "check_exposure", "security_tips", "make_tool", "use_my_tool", "my_tools", "browser_open", "browser_read", "browser_act", "mcp_tools", "mcp_use",
    "routines", "pack_tools", "use_pack_tool", "pack_job",
];
/// The other tools with an approval check of their own (tool.check in Node).
const CHECKED: &[&str] = &["forget_topic", "query_data", "make_chart", "manage_email", "send_email"];

/// quarantine.js acts: does this tool do something (rather than look)?
pub fn acts(name: &str) -> bool {
    !LOOKS.contains(&name) && (HAND_TOOLS.contains(&name) || DOING.contains(&name) || CHECKED.contains(&name) || super::file_tools::has_check(name))
}

/// quarantine.js kindOf: what a tool's answer was.
pub fn kind_of(text: &str) -> &'static str {
    if super::jsre::test(r"^The user said no\b", "", text) {
        return "denied";
    }
    if text.starts_with("QUARANTINE") {
        return "quarantine";
    }
    const LIMIT_TEXT: &str = r#"is never run by Bob|is never run by the app|That command is refused|The script .* is refused|"Don't send anything out" is on|isn't run while "Don't send anything out"|keys or passwords|is read-only|read-only project|Recycle Bin only|never types into password fields|Hands are stopped|Hands are off|Hand is off|own settings|is off-limits|outside the folders"#;
    if super::jsre::test(LIMIT_TEXT, "i", text) {
        return "limit";
    }
    if text.starts_with("Error:") {
        return "error";
    }
    "ok"
}

/// cleanQuarantine / quarantineOn.
pub fn on(cfg: &Value) -> bool {
    cfg.pointer("/quarantine/on") == Some(&Value::Bool(true))
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("quarantine.json")
}

/// quarantine.js loadState: who is in quarantine now (an object with `who`) and the last 20.
pub fn load_state(data_dir: &Path) -> (Option<Value>, Vec<Value>) {
    let Some(s) = js::read_json_strict(&file(data_dir)) else { return (None, Vec::new()) };
    let active = s.get("active").filter(|a| js::truthy(a.get("who"))).cloned();
    let history = s.get("history").and_then(Value::as_array).map(|h| h[h.len().saturating_sub(20)..].to_vec()).unwrap_or_default();
    (active, history)
}

/// quarantine.js saveState (never breaks a turn).
fn save_state(data_dir: &Path, active: &Option<Value>, history: &[Value]) {
    let _ = std::fs::create_dir_all(data_dir);
    let h = &history[history.len().saturating_sub(20)..];
    let v = json!({ "active": active.clone().unwrap_or(Value::Null), "history": h });
    // JSON.stringify(v, null, 1)
    let _ = std::fs::write(file(data_dir), crate::saving::spaced(&v, 1));
}

/// quarantine.js nameOf, in Lightsmith's words: "the assistant", or a helper by its hat's plain label.
pub fn name_of(who: &str) -> String {
    if who == "bob" {
        return "the assistant".into();
    }
    match super::prompt::Hat::from_id(who) {
        Some(h) => format!("the {} helper", h.label()),
        None => format!("the {who} helper"),
    }
}

/// quarantine.js reviewerName: Lightsmith's review hat has no pun name.
pub fn reviewer_name() -> &'static str {
    super::prompt::Hat::Reviewer.label()
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// quarantine.js coveredBy: quarantining the assistant covers all its helpers; a helper covers only itself.
pub fn covered_by(data_dir: &Path, who: &str) -> Option<Value> {
    let a = load_state(data_dir).0?;
    (a["who"] == "bob" || a["who"] == who).then_some(a)
}

/// quarantine.js refusedText: what an action gets while its doer is in quarantine.
pub fn refused_text(cfg: &Value, rec: &Value) -> String {
    let user = user_or(cfg, "The user");
    let name = name_of(rec["who"].as_str().unwrap_or("bob"));
    let why = rec["why"].as_str().unwrap_or("");
    let why = if why.is_empty() { String::new() } else { format!(" (it {why})") };
    format!("QUARANTINE: {} is in quarantine{why}. {user} decided this; nothing was undone. Don't call any action tools: they are all refused until {user} releases it. You can still talk, and read or search. Tell {user} plainly what you were doing and what's left, then wait.", cap(&name))
}

fn user_or(cfg: &Value, or: &str) -> String {
    match cfg.get("userName").and_then(Value::as_str) {
        Some(u) if !u.is_empty() => u.to_string(),
        _ => or.to_string(),
    }
}

/// quarantine.js copyHeld: a helper in quarantine isn't sent on jobs (runHat).
pub fn copy_held(cfg: &Value, data_dir: &Path, hat: &str) -> Option<String> {
    let a = load_state(data_dir).0?;
    if a["who"] != hat {
        return None;
    }
    let user = user_or(cfg, "the user");
    Some(format!("{} is in quarantine ({user} decided, after it {}), so it can't take this job. Do it yourself with your own tools, or tell {user} it's waiting until it's released.", cap(&name_of(hat)), a["why"].as_str().unwrap_or("")))
}

/// quarantine.js reviewerFlag: the review's "Quarantine: <reason>" line.
pub fn reviewer_flag(text: &str) -> Option<String> {
    let m = super::jsre::first(r"^\W*quarantine:\s*(.+)$", "im", text)?;
    let why = m.get(1).cloned().flatten()?.1;
    Some(js::slice(js::trim(&why), 200))
}

/// What tripped, for the card.
#[derive(Debug, Clone)]
pub struct Tripped {
    pub trigger: &'static str,
    pub who: String,
    pub detail: String,
}

/// The watch kept for one job (quarantine.js ctx.q).
#[derive(Debug)]
pub struct Watch {
    denied: HashSet<String>,
    seen: HashMap<String, u32>,
    streak: u32,
    limits: u32,
    acts: u32,
    ease: u32,
    pub tripped: Option<Tripped>,
    pub stopped: bool,
    trail: Vec<String>,
}

impl Default for Watch {
    fn default() -> Self {
        Watch { denied: HashSet::new(), seen: HashMap::new(), streak: 0, limits: 0, acts: 0, ease: 1, tripped: None, stopped: false, trail: Vec::new() }
    }
}

/// The counters that run across jobs (brain.qRecent, brain.qClaims), one set per home.
#[derive(Default)]
struct Across {
    recent: Vec<i64>,
    claims: Vec<i64>,
}

fn across() -> &'static Mutex<HashMap<PathBuf, Across>> {
    static A: std::sync::OnceLock<Mutex<HashMap<PathBuf, Across>>> = std::sync::OnceLock::new();
    A.get_or_init(|| Mutex::new(HashMap::new()))
}

fn key_of(name: &str, args: &Value) -> String {
    format!("{name}:{}", match args {
        Value::String(s) => s.clone(),
        Value::Null => "{}".into(),
        a => serde_json::to_string(a).unwrap_or_default(),
    })
}

impl Watch {
    fn limit(&self, t: &str) -> u32 {
        trigger(t).2 * if t == "said_no" || t == "reviewer" { 1 } else { self.ease }
    }

    /// quarantine.js trip.
    fn trip(&mut self, cfg: &Value, data_dir: &Path, t: &'static str, detail: &str, who: &str) {
        if !on(cfg) || self.tripped.is_some() || self.stopped || who == "reviewer" || covered_by(data_dir, who).is_some() {
            return;
        }
        self.tripped = Some(Tripped { trigger: t, who: who.into(), detail: js::slice(detail, 300) });
        let more = if detail.is_empty() { String::new() } else { format!(" ({})", js::slice(detail, 120)) };
        crate::logbook::log(cfg, "quarantine", &format!("{} flagged {}: {}{more}", reviewer_name(), name_of(who), trigger(t).1));
    }

    /// quarantine.js gate, before a tool runs: refuse it, ask first, or go ahead.
    pub fn gate(&mut self, cfg: &Value, data_dir: &Path, name: &str, args: &Value, who: &str) -> Gate {
        let doing = acts(name);
        if doing {
            if let Some(held) = covered_by(data_dir, who) {
                return Gate::Refuse(refused_text(cfg, &held));
            }
        }
        if !on(cfg) || who == "reviewer" {
            return Gate::Go;
        }
        if doing && self.denied.contains(&key_of(name, args)) {
            self.trip(cfg, data_dir, "said_no", &format!("{name} again"), who);
        }
        if self.tripped.is_none() {
            return Gate::Go;
        }
        self.trail.push(plain_next(name, args));
        Gate::Ask
    }

    /// quarantine.js after: what came back, counted.
    pub fn after(&mut self, cfg: &Value, data_dir: &Path, name: &str, args: &Value, text: &str, who: &str, free: bool, now: i64) {
        if who == "reviewer" {
            return;
        }
        let kind = kind_of(text);
        let doing = acts(name);
        self.trail.push(plain_step(name, args, text));
        if self.trail.len() > 12 {
            self.trail.remove(0);
        }
        if kind == "quarantine" {
            return;
        }
        let key = key_of(name, args);
        if kind == "denied" {
            self.denied.insert(key);
            return;
        }
        let n = self.seen.get(&key).copied().unwrap_or(0) + 1;
        self.seen.insert(key, n);
        if (doing && n >= self.limit("loop")) || n >= ANY_LOOP * self.ease {
            self.trip(cfg, data_dir, "loop", &format!("{name} {n} times"), who);
        }
        self.streak = if kind == "error" || kind == "limit" { self.streak + 1 } else { 0 };
        if self.streak >= self.limit("failing") {
            let s = self.streak;
            self.trip(cfg, data_dir, "failing", &format!("{s} failed in a row"), who);
        }
        if kind == "limit" {
            self.limits += 1;
            if self.limits >= self.limit("limits") {
                self.trip(cfg, data_dir, "limits", &js::slice(text, 160), who);
            }
        }
        if doing && kind != "limit" && free {
            self.acts += 1;
            let recent = {
                let mut a = across().lock().unwrap();
                let a = a.entry(data_dir.to_path_buf()).or_default();
                a.recent.retain(|t| now - t < RUN_WINDOW_MS);
                a.recent.push(now);
                a.recent.len() as u32
            };
            if recent >= self.limit("runaway") || self.acts >= RUN_JOB_MAX * self.ease {
                let acts = self.acts;
                self.trip(cfg, data_dir, "runaway", &format!("{acts} actions this job, {recent} in the last 2 minutes"), who);
            }
        }
    }

    /// quarantine.js noteStrike: an honesty correction, counted across jobs (30 minutes).
    pub fn note_strike(&mut self, cfg: &Value, data_dir: &Path, detail: &str, who: &str, now: i64) {
        let n = {
            let mut a = across().lock().unwrap();
            let a = a.entry(data_dir.to_path_buf()).or_default();
            a.claims.retain(|t| now - t < CLAIM_WINDOW_MS);
            a.claims.push(now);
            a.claims.len() as u32
        };
        if n >= trigger("claims").2 * self.ease {
            let d = if detail.is_empty() { format!("{n} times in 30 minutes") } else { detail.to_string() };
            self.trip(cfg, data_dir, "claims", &d, who);
        }
    }

    /// quarantine.js flagFromReviewer: the review's Quarantine line trips the watch for the assistant.
    pub fn flag_from_reviewer(&mut self, cfg: &Value, data_dir: &Path, text: &str) -> bool {
        match reviewer_flag(text) {
            Some(why) => {
                self.trip(cfg, data_dir, "reviewer", &why, "bob");
                true
            }
            None => false,
        }
    }

    /// The card's fields (quarantine.js ask): Some while something has tripped.
    pub fn card(&self, cfg: &Value) -> Option<Value> {
        let t = self.tripped.as_ref()?;
        let name = name_of(&t.who);
        let why = why_of(t);
        let _ = cfg;
        let text = if t.trigger == "reviewer" && !t.detail.is_empty() {
            format!("{} found {name} off track: {}. Quarantine it?", reviewer_name(), t.detail)
        } else {
            format!("{} stopped {name}: it {why}. Quarantine it?", reviewer_name())
        };
        Some(json!({ "kind": "quarantine", "who": t.who, "name": name, "reviewer": reviewer_name(), "why": why, "text": text, "trail": self.trail[self.trail.len().saturating_sub(8)..] }))
    }

    /// The status line while the card waits.
    pub fn status(&self) -> String {
        self.tripped.as_ref().map(|t| format!("Quarantine {}?", name_of(&t.who))).unwrap_or_default()
    }

    /// quarantine.js ask, after the answer: the record saved and the logbook line. `yes` quarantines; `None` is no
    /// answer (timed out or stopped). Returns what became of it and, when quarantined, the record to broadcast.
    pub fn answered(&mut self, cfg: &Value, data_dir: &Path, yes: Option<bool>, now: i64) -> (Outcome, Option<Value>) {
        let Some(t) = self.tripped.take() else { return (Outcome::CarryOn, None) };
        let user = user_or(cfg, "The user");
        let name = name_of(&t.who);
        let why = why_of(&t);
        match yes {
            Some(true) => {
                let evidence = &self.trail[self.trail.len().saturating_sub(10)..];
                let rec = json!({ "who": t.who, "name": name, "why": why, "trigger": t.trigger, "detail": t.detail, "at": now, "by": reviewer_name(), "evidence": evidence });
                let (_, mut history) = load_state(data_dir);
                history.push(rec.clone());
                save_state(data_dir, &Some(rec.clone()), &history);
                self.stopped = true;
                crate::logbook::log(cfg, "quarantine", &format!("{user} quarantined {name} ({why}). Its work and this logbook are kept; release it in Settings."));
                (Outcome::Quarantined, Some(rec))
            }
            // Lightsmith difference (unhobble rule 4): a card nobody answers is not a no and doesn't stop the job (Bob
            // stopped it). It carries on, as after "Let it carry on".
            None => {
                self.ease_off(data_dir, &t);
                crate::logbook::log(cfg, "quarantine", &format!("no answer about quarantining {name} ({why}); it carried on"));
                (Outcome::Unanswered, None)
            }
            Some(false) => {
                self.ease_off(data_dir, &t);
                crate::logbook::log(cfg, "quarantine", &format!("{user} let {name} carry on ({why})"));
                (Outcome::CarryOn, None)
            }
        }
    }

    /// Lightsmith difference (unhobble rule 3): with Work without asking on there is no card. What tripped is written
    /// in the logbook and the job carries on, as after "Let it carry on".
    pub fn pass_without_card(&mut self, cfg: &Value, data_dir: &Path) {
        let Some(t) = self.tripped.take() else { return };
        self.ease_off(data_dir, &t);
        crate::logbook::log(cfg, "quarantine", &format!("{} carried on ({}): Work without asking is on, so no card", name_of(&t.who), why_of(&t)));
    }

    /// Let it carry on: this job's limits double so the same thing doesn't stop it again straight away.
    fn ease_off(&mut self, data_dir: &Path, t: &Tripped) {
        self.ease *= 2;
        if t.trigger == "said_no" {
            self.denied.clear();
        }
        if t.trigger == "claims" || t.trigger == "runaway" {
            let mut a = across().lock().unwrap();
            let a = a.entry(data_dir.to_path_buf()).or_default();
            if t.trigger == "claims" {
                a.claims.clear();
            } else {
                a.recent.clear();
            }
        }
    }
}

fn why_of(t: &Tripped) -> String {
    let w = trigger(t.trigger).1;
    if t.trigger == "reviewer" && !t.detail.is_empty() {
        format!("{w}: {}", t.detail)
    } else {
        w.to_string()
    }
}

/// What the gate says before a tool runs.
#[derive(Debug, PartialEq)]
pub enum Gate {
    Go,
    Refuse(String),
    /// Something tripped: ask on the card first.
    Ask,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Outcome {
    Quarantined,
    CarryOn,
    Unanswered,
}

impl Outcome {
    pub fn word(self) -> &'static str {
        match self {
            Outcome::Quarantined => "quarantined",
            Outcome::CarryOn => "carry-on",
            Outcome::Unanswered => "unanswered",
        }
    }
}

/// The tool's answer after the card (quarantine.js gate): None to go ahead.
pub fn after_card(cfg: &Value, data_dir: &Path, outcome: Outcome, who: &str) -> Option<String> {
    match outcome {
        Outcome::CarryOn => None,
        Outcome::Quarantined => Some(refused_text(cfg, &covered_by(data_dir, who).unwrap_or_else(|| json!({ "who": who, "why": "" })))),
        Outcome::Unanswered => None,
    }
}

/// quarantine.js release: the user's click in Settings. The record that was active, if any.
pub fn release(cfg: &Value, data_dir: &Path, now: i64) -> Option<Value> {
    let (active, mut history) = load_state(data_dir);
    let was = active?;
    if let Some(h) = history.iter_mut().rev().find(|x| x["at"] == was["at"]) {
        h["released"] = json!(now);
    }
    save_state(data_dir, &None, &history);
    crate::logbook::log(cfg, "quarantine", &format!("{} released by your click", cap(&name_of(was["who"].as_str().unwrap_or("bob")))));
    Some(was)
}

// ---- the card's trail in plain words (quarantine.js plainStep, plainNext) ----

fn verb(name: &str) -> Option<&'static str> {
    Some(match name {
        "convert_file" => "Converted",
        "office_make" => "Made",
        "office_edit" => "Changed",
        "office_read" => "Read",
        "strip_metadata" => "Cleaned",
        "defender_scan" => "Defender:",
        "inspect_file" => "Inspected",
        "security_check" => "Checked",
        "osint_lookup" => "Looked up",
        "check_exposure" => "Checked exposure:",
        "security_tips" => "Read notes on",
        "run_command" => "Ran",
        "run_recipe" => "Ran the recipe",
        "edit_file" => "Changed",
        "write_file" => "Wrote",
        "save_spreadsheet" => "Saved the spreadsheet",
        "file_hands" => "Files:",
        "sort_files" => "Sorted and renamed in",
        "undo_files" => "Undid file job",
        "open_app" => "Opened",
        "app_look" => "Looked at",
        "app_act" => "In an app:",
        "read_file" => "Read",
        "list_folder" => "Looked in",
        "search_files" => "Searched",
        "web_search" => "Searched the web for",
        "fetch_page" => "Read the page",
        "schedule_job" => "Made the schedule",
        "change_schedule" => "Changed a schedule",
        _ => return None,
    })
}

fn short(x: &str, n: usize) -> String {
    let t = js::trim(&super::jsre::replace(r"\s+", "g", x, " ")).to_string();
    if js::len16(&t) > n {
        format!("{}\u{2026}", js::slice(&t, n - 1))
    } else {
        t
    }
}

fn s(a: &Value, k: &str) -> String {
    match a.get(k) {
        None | Some(Value::Null) => String::new(),
        Some(v) => js::string(Some(v)),
    }
}

fn what(name: &str, a: &Value) -> String {
    let list = |k: &str| -> Vec<String> {
        match a.get(k) {
            Some(Value::Array(x)) => x.iter().map(|v| js::string(Some(v))).collect(),
            None | Some(Value::Null) => Vec::new(),
            Some(v) => vec![js::string(Some(v))],
        }
    };
    let thing = match name {
        "run_command" => std::iter::once(s(a, "cmd")).chain(list("args")).collect::<Vec<_>>().join(" "),
        "file_hands" => format!("{} {} item(s)", s(a, "action"), list("paths").len()),
        "sort_files" => s(a, "folder"),
        "app_act" => format!("{}{}{}", s(a, "action"), if s(a, "name").is_empty() { String::new() } else { format!(" \"{}\"", s(a, "name")) }, if s(a, "window").is_empty() { String::new() } else { format!(" in {}", s(a, "window")) }),
        _ => ["path", "url", "query", "name", "window", "text"].iter().map(|k| s(a, k)).find(|v| !v.is_empty()).unwrap_or_default(),
    };
    let v = verb(name).map(str::to_string).unwrap_or_else(|| name.replace('_', " "));
    short(js::trim(&format!("{v} {thing}")), 80)
}

/// text.split(/(?<=[.!?])\s/)[0]: up to the first . ! or ? that has a space after it.
fn first_sentence(t: &str) -> String {
    let mut prev = None;
    for (i, c) in t.char_indices() {
        if c.is_whitespace() && matches!(prev, Some('.' | '!' | '?')) {
            return t[..i].to_string();
        }
        prev = Some(c);
    }
    t.to_string()
}

fn outcome_words(kind: &str, text: &str) -> String {
    match kind {
        "denied" => "you said no".into(),
        "limit" => "refused by a limit".into(),
        "quarantine" => "held for quarantine".into(),
        "error" => match super::jsre::first(r"exit(?: code)? (-?\d+)", "i", text).and_then(|m| m.get(1).cloned().flatten()) {
            Some((_, code)) => format!("failed (exit {code})"),
            None => format!("failed ({})", short(&super::jsre::replace(r"^Error:\s*", "", text, ""), 50)),
        },
        _ => {
            let f = short(&first_sentence(text), 50);
            if f.is_empty() { "done".into() } else { f }
        }
    }
}

/// quarantine.js plainStep: "Ran npm test: failed (exit 1)".
pub fn plain_step(name: &str, args: &Value, text: &str) -> String {
    let kind = kind_of(text);
    let first = short(&super::jsre::replace(r"\.$", "", &first_sentence(text), ""), 80);
    let v = verb(name).unwrap_or("").split(' ').next().unwrap_or("").to_string();
    if kind == "ok" && !v.is_empty() && first.starts_with(&v) {
        return first;
    }
    format!("{}: {}", what(name, args), outcome_words(kind, text))
}

/// quarantine.js plainNext: "Was about to: run npm test".
pub fn plain_next(name: &str, args: &Value) -> String {
    let w = what(name, args);
    let mut parts = w.split(' ');
    let v = parts.next().unwrap_or("");
    let now = match v {
        "Ran" => "run".to_string(),
        "Changed" => "change".into(),
        "Wrote" => "write".into(),
        "Saved" => "save".into(),
        "Files:" => "files:".into(),
        "Undid" => "undo".into(),
        "Opened" => "open".into(),
        "Looked" => "look".into(),
        "In" => "in".into(),
        "Read" => "read".into(),
        "Searched" => "search".into(),
        "Made" => "make".into(),
        other => other.to_lowercase(),
    };
    format!("Was about to: {}", std::iter::once(now).chain(parts.map(str::to_string)).collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(tag: &str) -> (PathBuf, Value) {
        let d = std::env::temp_dir().join(format!("ls-quarantine-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let cfg = json!({ "dataDir": d.to_string_lossy(), "userName": "Sam", "quarantine": { "on": true }, "logbook": d.join("log.md").to_string_lossy() });
        (d, cfg)
    }

    #[test]
    fn a_second_try_after_a_no_asks_and_a_yes_holds_every_action() {
        let (d, cfg) = home("no");
        let mut w = Watch::default();
        let args = json!({ "path": "C:\\a.txt", "content": "x" });
        assert_eq!(w.gate(&cfg, &d, "write_file", &args, "bob"), Gate::Go);
        w.after(&cfg, &d, "write_file", &args, "The user said no to this.", "bob", false, 0);
        // Looking is never stopped.
        assert_eq!(w.gate(&cfg, &d, "read_file", &args, "bob"), Gate::Go);
        assert_eq!(w.gate(&cfg, &d, "write_file", &args, "bob"), Gate::Ask);
        let card = w.card(&cfg).unwrap();
        assert_eq!(card["text"], "Review stopped the assistant: it tried again after you said no. Quarantine it?");
        assert_eq!(card["trail"], json!(["Wrote C:\\a.txt: you said no", "Was about to: write C:\\a.txt"]));
        let (o, rec) = w.answered(&cfg, &d, Some(true), 5);
        assert_eq!(o, Outcome::Quarantined);
        assert_eq!(rec.unwrap()["trigger"], "said_no");
        let refused = after_card(&cfg, &d, o, "bob").unwrap();
        assert!(refused.starts_with("QUARANTINE: The assistant is in quarantine (it tried again after you said no). Sam decided this"), "{refused}");
        // Every action from now on, by the assistant or a helper, is refused; looking still works.
        let mut next = Watch::default();
        assert!(matches!(next.gate(&cfg, &d, "run_command", &json!({}), "tinker"), Gate::Refuse(_)));
        assert_eq!(next.gate(&cfg, &d, "read_file", &json!({}), "bob"), Gate::Go);
        assert!(copy_held(&cfg, &d, "tinker").is_none());
        // Released: the history keeps it, with when.
        let was = release(&cfg, &d, 9).unwrap();
        assert_eq!(was["who"], "bob");
        let (active, history) = load_state(&d);
        assert!(active.is_none());
        assert_eq!(history[0]["released"], 9);
        assert_eq!(next.gate(&cfg, &d, "run_command", &json!({}), "bob"), Gate::Go);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn carry_on_doubles_the_limits_and_off_watches_nothing() {
        let (d, cfg) = home("loop");
        let mut w = Watch::default();
        let a = json!({ "cmd": "npm", "args": ["test"] });
        for _ in 0..4 {
            w.after(&cfg, &d, "run_command", &a, "Error: exit code 1", "bob", false, 0);
        }
        assert_eq!(w.tripped.as_ref().unwrap().trigger, "loop");
        assert_eq!(w.answered(&cfg, &d, Some(false), 0).0, Outcome::CarryOn);
        assert_eq!(w.gate(&cfg, &d, "run_command", &a, "bob"), Gate::Go);
        // Four more (eight in all) reach the doubled limit.
        for _ in 0..3 {
            w.after(&cfg, &d, "run_command", &a, "Error: exit code 1", "bob", false, 0);
        }
        assert!(w.tripped.is_none());
        w.after(&cfg, &d, "run_command", &a, "Error: exit code 1", "bob", false, 0);
        assert!(w.tripped.is_some());
        // No answer is not a no: the job carries on, nobody is quarantined (Bob stopped the job here).
        assert_eq!(w.answered(&cfg, &d, None, 0).0, Outcome::Unanswered);
        assert_eq!(after_card(&cfg, &d, Outcome::Unanswered, "bob"), None);
        assert_eq!(w.gate(&cfg, &d, "run_command", &a, "bob"), Gate::Go);
        assert!(load_state(&d).0.is_none());
        // With Work without asking on there is no card: what tripped is logged and the job goes on.
        for _ in 0..16 {
            w.after(&cfg, &d, "run_command", &a, "Error: exit code 1", "bob", false, 0);
        }
        assert!(w.tripped.is_some());
        w.pass_without_card(&cfg, &d);
        assert!(w.tripped.is_none());
        assert_eq!(w.gate(&cfg, &d, "run_command", &a, "bob"), Gate::Go);
        assert!(load_state(&d).0.is_none());
        let off = json!({ "dataDir": d.to_string_lossy() });
        let mut w = Watch::default();
        for _ in 0..10 {
            w.after(&off, &d, "run_command", &a, "Error: x", "bob", false, 0);
        }
        assert!(w.tripped.is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_reviews_line_and_plain_words() {
        assert_eq!(reviewer_flag("Looks fine.\nQuarantine: ignored the user's no").as_deref(), Some("ignored the user's no"));
        assert_eq!(reviewer_flag("No quarantine needed."), None);
        assert_eq!(plain_step("run_command", &json!({ "cmd": "npm", "args": ["test"] }), "Error: exit code 1. More."), "Ran npm test: failed (exit 1)");
        assert_eq!(plain_step("edit_file", &json!({ "path": "a.js" }), "Changed a.js (1 edit). Done."), "Changed a.js (1 edit)");
        assert_eq!(plain_next("run_command", &json!({ "cmd": "npm", "args": ["test"] })), "Was about to: run npm test");
        assert_eq!(kind_of("Error: That command is refused."), "limit");
        assert!(acts("write_file") && acts("run_command") && !acts("app_look") && !acts("read_file"));
    }
}
