//! howtos.js: "Learn how-tos" (Settings: Learn procedures, `howtos`; on by default here, off in Bob). Steps from a job that went well,
//! kept as plain text in `<dataDir>/howtos.json` (the same file and fields as Bob, so his how-tos carry over). A
//! how-to is never code: it can't run or approve anything, and every tool still asks on its own card.
//!
//! Deliberate differences from Bob (owner, 20 Dec 2026: in Bob the saved how-tos were "always out of context or hyper
//! specific"):
//!   * Offered only for a repeated job. Bob offered a card after almost any job of 3 or more steps; Lightsmith offers
//!     one only when the same kind of job (same kinds of steps, a similar request) has gone well before
//!     (`howtos-seen.json` keeps the last 50 for 60 days). Asking for it (save_howto) still works at once.
//!   * Saved in general words. Paths, file names, addresses, links, numbers and quoted text become "the file", "the
//!     page", "a number" and so on, in the request and in every step, so a how-to fits the next job of its kind,
//!     not only the one it came from.
//!   * Brought back only on a close match: at least 3 shared words (Bob: 2) and 60% of the shorter side, and the
//!     note says to use it only if it fits and ignore it otherwise (Bob: "Follow these steps").
//!   * Retired when it doesn't fit: a how-to brought back on a turn that used none of its tools counts a miss; after
//!     2 misses in a row it isn't brought back until it's edited or saved again.
//!   * Matching is by words only. Bob also matches by meaning when the Memory model is running; that side isn't
//!     ported (unproven in our lab, as we have yet to test).

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use super::jsre;
use super::recall::{overlap, words};
use crate::js;

pub const MAX_HOWTOS: usize = 100;
pub const MAX_STEPS: usize = 12;
pub const MIN_STEPS: usize = 3;
const MAX_NAME: usize = 60;
const MAX_WHEN: usize = 200;
const MAX_STEP: usize = 160;
pub const OFFER_MS: i64 = 10 * 60_000;
pub const KEEP_DELETED_MS: i64 = 30 * 24 * 60 * 60_000;
/// A match: this share of the shorter side's words, and at least this many words shared.
/// howtos.js MEANING_MATCH.
const MEANING_MATCH: f64 = 0.78;
const WORD_MATCH: f64 = 0.6;
const MIN_SHARED: usize = 3;
/// Brought back this many times in a row without any of its tools being used: not brought back again.
pub const MISSES_TO_REST: u64 = 2;
/// The jobs that went well, kept to see a job repeat: how many, and for how long.
const SEEN_KEEP: usize = 50;
const SEEN_MS: i64 = 60 * 24 * 60 * 60_000;
/// Same kind of job: this share of the tool kinds in common, and this share of the request's words.
const SAME_TOOLS: f64 = 0.5;
const SAME_WORDS: f64 = 0.34;

/// Tools that aren't steps of the job itself (bookkeeping, help, the toolbox).
const NOT_STEPS: &[&str] = &["use_tools", "bob_help", "notice_board", "reminders", "remember", "pick_session", "show_made", "ask_together", "save_howto", "my_howtos", "forget_topic", "ask_specialist"];

/// On unless switched off (Bob: off unless switched on). Owner's rule, 8 Dec 2026: a working feature is on by default.
pub fn on(cfg: &Value) -> bool {
    cfg.get("howtos") != Some(&Value::Bool(false))
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("howtos.json")
}

fn seen_file(data_dir: &Path) -> PathBuf {
    data_dir.join("howtos-seen.json")
}

fn write(f: &Path, v: &Value) {
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let part = f.with_extension("json.part");
    if std::fs::write(&part, super::file_tools::json_spaced(v, 1)).is_ok() {
        let _ = std::fs::rename(&part, f);
    }
}

fn clip(s: &str, n: usize) -> String {
    js::slice(s.trim(), n).trim().to_string()
}

/// One finished step of a turn (howtos.js trailStep). None for bookkeeping tools.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub tool: String,
    pub did: String,
    pub failed: bool,
}

pub fn trail_step(name: &str, summary: &str, text: &str) -> Option<Step> {
    if name.is_empty() || NOT_STEPS.contains(&name) {
        return None;
    }
    let failed = jsre::test(r"^Error:|said no|Not done again|Not for this job", "", text);
    Some(Step { tool: name.to_string(), did: clip(if summary.is_empty() { name } else { summary }, MAX_STEP), failed })
}

/// howtos.js worthOffering: enough good steps, more than one kind, and the job didn't end on a failure. The steps are
/// in general words already.
pub fn worth_offering(trail: &[Step]) -> Option<Vec<Value>> {
    if trail.last().is_some_and(|s| s.failed) {
        return None;
    }
    let mut good: Vec<(String, String)> = Vec::new();
    for s in trail.iter().filter(|s| !s.failed) {
        if !good.iter().any(|(t, d)| t == &s.tool && d == &s.did) {
            good.push((s.tool.clone(), s.did.clone()));
        }
    }
    let kinds: std::collections::HashSet<&String> = good.iter().map(|(t, _)| t).collect();
    if good.len() < MIN_STEPS || kinds.len() < 2 {
        return None;
    }
    // In general words; the same step done to several things in a row ("read the file", three times) is one step.
    let mut out: Vec<Value> = Vec::new();
    for (tool, did) in good {
        let did = general(&did);
        if did.is_empty() || out.last().is_some_and(|l| l["tool"] == json!(tool) && l["did"] == json!(did)) {
            continue;
        }
        out.push(json!({ "tool": tool, "did": did }));
    }
    out.truncate(MAX_STEPS);
    Some(out)
}

/// The details of one job swapped for general words, so the how-to fits the next job of its kind.
pub fn general(text: &str) -> String {
    let mut t = text.to_string();
    for (pat, with) in [
        (r#"https?://[^\s"'<>)]+"#, "the page"),
        (r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+", "the address"),
        (r#""[^"\n]{1,200}""#, "the given text"),
        ("\u{201c}[^\u{201d}\n]{1,200}\u{201d}", "the given text"),
        (r"`[^`\n]{1,200}`", "the given text"),
        (r"(?<![\w'])'[^'\n]{2,200}'(?![\w'])", "the given text"),
        (r#"(?:[A-Za-z]:[\\/]|~[\\/]|\.{1,2}[\\/]|[\\/])[^\s,;"']+[\\/]?"#, "the path"),
        (r"\b[\w-]+(?:[\\/][\w.-]+)+\b", "the path"),
        (r"\b[\w-]{1,80}\.[A-Za-z][A-Za-z0-9]{0,4}\b", "the file"),
        (r"\b\d[\d,.:/-]*\b", "a number"),
    ] {
        t = jsre::replace(pat, "g", &t, with);
    }
    let t = jsre::replace_js(r"\b(the (?:file|path|page|given text|address)|a number)(?:(?:,\s*|\s+and\s+|\s+)\1)+\b", "g", &t, "$1");
    jsre::replace(r"\s+", "g", &t, " ").trim().to_string()
}

/// howtos.js nameFrom: a short name from the request's first sentence.
pub fn name_from(text: &str) -> String {
    let first = jsre::replace(r"(?<=[.!?])\s[\s\S]*|\n[\s\S]*", "", &js::slice(text, 200), "");
    let s = jsre::replace(r"^(?:please|bob|hey bob|can you|could you|would you)[, ]+", "i", &first, "");
    let mut s = jsre::replace(r"[.!?]+$", "", &s, "").trim().to_string();
    if s.chars().count() > MAX_NAME {
        let cut = js::slice(&s, MAX_NAME);
        let at_word = jsre::replace(r"\s+\S*$", "", &cut, "");
        s = if at_word.is_empty() { cut } else { at_word };
    }
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => "A job that worked".into(),
    }
}

fn clean_steps(steps: &Value) -> Vec<Value> {
    let list: Vec<Value> = match steps {
        Value::Array(a) => a.clone(),
        Value::String(s) => s.split('\n').map(|x| json!(x)).collect(),
        _ => Vec::new(),
    };
    list.iter()
        .map(|s| match s {
            Value::String(x) => json!({ "did": x }),
            v => v.clone(),
        })
        .filter_map(|s| {
            let did = clip(&jsre::replace(r"^\s*\d+[.)]\s*", "", &js::string_or_empty(s.get("did")), ""), MAX_STEP);
            if did.is_empty() {
                return None;
            }
            let mut o = json!({ "did": did });
            let tool = js::string_or_empty(s.get("tool"));
            if !tool.is_empty() {
                o["tool"] = json!(clip(&tool, 40));
            }
            Some(o)
        })
        .take(MAX_STEPS)
        .collect()
}

/// Everything on file, deleted ones too; those 30 days past their delete are dropped (and the file written without
/// them).
pub fn load_all(data_dir: &Path, now: i64) -> Vec<Value> {
    let list = std::fs::read_to_string(file(data_dir)).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok()).and_then(|d| d.get("howtos").and_then(Value::as_array).cloned()).unwrap_or_default();
    let list: Vec<Value> = list.into_iter().filter(|r| r.is_object()).collect();
    let keep: Vec<Value> = list.iter().filter(|r| !(js::truthy(r.get("deleted")) && now - js::number(r.get("deleted")) as i64 > KEEP_DELETED_MS)).cloned().collect();
    if keep.len() != list.len() {
        save(data_dir, &keep);
    }
    keep
}

fn live(list: &[Value]) -> Vec<Value> {
    list.iter().filter(|r| !js::truthy(r.get("deleted"))).cloned().collect()
}

pub fn save(data_dir: &Path, list: &[Value]) {
    let live: Vec<Value> = live(list).into_iter().take(MAX_HOWTOS).collect();
    let gone: Vec<Value> = list.iter().filter(|r| js::truthy(r.get("deleted"))).cloned().collect();
    let all = [live, gone].concat();
    write(&file(data_dir), &json!({ "howtos": all }));
}

fn without_vec(r: &Value) -> Value {
    let mut o = r.as_object().cloned().unwrap_or_default();
    o.remove("vec");
    Value::Object(o)
}

/// The live how-tos, most recently used (or made) first.
pub fn list(data_dir: &Path, now: i64) -> Vec<Value> {
    let mut l: Vec<Value> = live(&load_all(data_dir, now)).iter().map(without_vec).collect();
    let when = |r: &Value| if js::truthy(r.get("lastUsed")) { js::number(r.get("lastUsed")) } else { js::number(r.get("made")) };
    l.sort_by(|a, b| when(b).partial_cmp(&when(a)).unwrap_or(std::cmp::Ordering::Equal));
    l
}

/// A new how-to (the card's Save, or the person's own). Its request and steps are kept in general words.
pub fn add(data_dir: &Path, name: &str, when: &str, steps: &Value, now: i64, id: String) -> Result<Value, String> {
    let mut all = load_all(data_dir, now);
    let s = clean_steps(steps);
    if s.is_empty() {
        return Err("A how-to needs at least one step.".into());
    }
    if live(&all).len() >= MAX_HOWTOS {
        return Err(format!("I can keep {MAX_HOWTOS} how-tos. Delete one in Settings first."));
    }
    let when = clip(when, MAX_WHEN);
    let name = clip(name, MAX_NAME);
    let r = json!({ "id": id, "name": if name.is_empty() { name_from(&when) } else { name }, "when": when, "steps": s, "made": now, "used": 0 });
    all.insert(0, r.clone());
    save(data_dir, &all);
    Ok(r)
}

/// The person's own edit. A how-to resting after misses comes back with it.
pub fn edit(data_dir: &Path, id: &str, body: &Value, now: i64) -> Result<Value, String> {
    let mut all = load_all(data_dir, now);
    let Some(r) = all.iter_mut().find(|x| x["id"] == json!(id) && !js::truthy(x.get("deleted"))) else { return Err("No such how-to.".into()) };
    if let Some(n) = body.get("name").and_then(Value::as_str).map(|n| clip(n, MAX_NAME)).filter(|n| !n.is_empty()) {
        r["name"] = json!(n);
    }
    if let Some(w) = body.get("when").and_then(Value::as_str) {
        r["when"] = json!(clip(w, MAX_WHEN));
    }
    if let Some(st) = body.get("steps").filter(|s| !s.is_null()) {
        let s = clean_steps(st);
        if s.is_empty() {
            return Err("A how-to needs at least one step.".into());
        }
        r["steps"] = json!(s);
    }
    let o = r.as_object_mut().expect("a how-to is an object");
    o.insert("edited".into(), json!(true));
    o.remove("vec");
    o.remove("misses");
    let out = without_vec(r);
    save(data_dir, &all);
    Ok(out)
}

/// Delete puts it on the shelf for 30 days; it stops being used at once.
pub fn remove(data_dir: &Path, id: &str, now: i64) -> bool {
    let mut all = load_all(data_dir, now);
    let Some(r) = all.iter_mut().find(|x| x["id"] == json!(id) && !js::truthy(x.get("deleted"))) else { return false };
    r["deleted"] = json!(now);
    save(data_dir, &all);
    true
}

/// The one how-to that fits this request, or None: a close word match, and not resting after misses.
pub fn find_match(data_dir: &Path, text: &str, now: i64) -> Option<Value> {
    find_match_by(data_dir, text, now, None)
}

/// howtos.js match with the turn's vector (brain.recallVec): a how-to with a fresh vector also fits above 0.78 by
/// meaning, and the better of its two scores counts.
pub fn find_match_by(data_dir: &Path, text: &str, now: i64, q: Option<&[f64]>) -> Option<Value> {
    let asked = words(text);
    if asked.len() < MIN_SHARED {
        return None;
    }
    let mut best: Option<(f64, Value)> = None;
    for r in live(&load_all(data_dir, now)) {
        if js::number(r.get("misses")) as u64 >= MISSES_TO_REST {
            continue;
        }
        let about = format!("{} {}", js::string_or_empty(r.get("name")), js::string_or_empty(r.get("when")));
        let theirs = words(&about);
        let shared = asked.iter().filter(|w| theirs.contains(w)).count();
        let w = overlap(text, &about);
        let mut sc = if shared >= MIN_SHARED && w >= WORD_MATCH { w } else { 0.0 };
        if let (Some(q), Some(v)) = (q, super::meaning::fresh_vec(&r)) {
            let c = super::meaning::cosine(q, &v);
            if c >= MEANING_MATCH {
                sc = sc.max(c);
            }
        }
        if sc > 0.0 && best.as_ref().is_none_or(|(s, _)| sc > *s) {
            best = Some((sc, without_vec(&r)));
        }
    }
    best.map(|(_, r)| r)
}

/// What goes in the turn note for a matched how-to.
pub fn prompt(r: &Value, user: &str) -> String {
    let name = js::string_or_empty(r.get("name"));
    let when = js::string_or_empty(r.get("when"));
    let steps: Vec<String> = r["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, s)| {
            let tool = js::string_or_empty(s.get("tool"));
            format!("{}. {}{}", i + 1, js::string_or_empty(s.get("did")), if tool.is_empty() { String::new() } else { format!(" ({tool})") })
        })
        .collect();
    format!(
        "A how-to saved from a job like this that worked before (\"{name}\", for: {}). Use it only if it fits what {user} asked now; if this is a different job, ignore it. Fill in this request's own names, files and details, and skip a step that doesn't fit. It doesn't replace any OK: tools that ask still ask.\n{}",
        if when.is_empty() { &name } else { &when },
        steps.join("\n")
    )
}

/// The chat line when a how-to is brought back.
pub fn using_line(r: &Value) -> String {
    format!("Using the how-to \"{}\"", js::string_or_empty(r.get("name")))
}

/// After a turn that brought a how-to back: used (one of its tools ran) or a miss. A failed turn changes nothing.
pub fn after_use(data_dir: &Path, id: &str, tools_run: &[String], now: i64) {
    let mut all = load_all(data_dir, now);
    let Some(r) = all.iter_mut().find(|x| x["id"] == json!(id) && !js::truthy(x.get("deleted"))) else { return };
    let mine: Vec<String> = r["steps"].as_array().into_iter().flatten().map(|s| js::string_or_empty(s.get("tool"))).filter(|t| !t.is_empty()).collect();
    let fit = tools_run.iter().any(|t| mine.contains(t));
    if fit {
        r["used"] = json!(js::number(r.get("used")) as u64 + 1);
        r["lastUsed"] = json!(now);
        if let Some(o) = r.as_object_mut() {
            o.remove("misses");
        }
    } else {
        r["misses"] = json!(js::number(r.get("misses")) as u64 + 1);
    }
    save(data_dir, &all);
}

/// Whether a saved how-to already covers this request (no second card for the same job).
pub fn covered(data_dir: &Path, text: &str, now: i64) -> bool {
    let g = general(text);
    live(&load_all(data_dir, now)).iter().any(|r| overlap(&g, &format!("{} {}", js::string_or_empty(r.get("name")), js::string_or_empty(r.get("when")))) >= 0.8)
}

fn tool_kinds(steps: &[Value]) -> Vec<String> {
    let mut t: Vec<String> = steps.iter().map(|s| js::string_or_empty(s.get("tool"))).filter(|t| !t.is_empty()).collect();
    t.sort();
    t.dedup();
    t
}

fn jaccard(a: &[String], b: &[String]) -> f64 {
    let both = a.iter().filter(|x| b.contains(x)).count();
    let any = a.len() + b.len() - both;
    if any == 0 {
        0.0
    } else {
        both as f64 / any as f64
    }
}

/// A job that went well: true when the same kind of job went well before (then it's worth a card), else it's noted
/// for next time. The earlier one is used up either way it matches.
pub fn seen_before(data_dir: &Path, when: &str, steps: &[Value], now: i64) -> bool {
    let f = seen_file(data_dir);
    let mut list: Vec<Value> = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|d| d.get("jobs").and_then(Value::as_array).cloned()).unwrap_or_default();
    list.retain(|j| now - js::number(j.get("at")) as i64 <= SEEN_MS);
    let tools = tool_kinds(steps);
    let at = list.iter().position(|j| {
        let theirs: Vec<String> = j["tools"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        jaccard(&tools, &theirs) >= SAME_TOOLS && overlap(when, &js::string_or_empty(j.get("when"))) >= SAME_WORDS
    });
    let again = match at {
        Some(i) => {
            list.remove(i);
            true
        }
        None => {
            list.insert(0, json!({ "when": when, "tools": tools, "at": now }));
            list.truncate(SEEN_KEEP);
            false
        }
    };
    write(&f, &json!({ "jobs": list }));
    again
}

/// One card's offer, kept until it's answered or 10 minutes pass.
#[derive(Clone, Debug)]
pub struct Offer {
    pub id: String,
    pub session: String,
    pub name: String,
    pub when: String,
    pub steps: Vec<Value>,
    pub at: i64,
}

fn offers() -> &'static Mutex<HashMap<String, Offer>> {
    static O: OnceLock<Mutex<HashMap<String, Offer>>> = OnceLock::new();
    O.get_or_init(Default::default)
}

pub fn offer(id: String, session: &str, when: &str, steps: Vec<Value>, name: &str, now: i64) -> Offer {
    let mut m = offers().lock().unwrap();
    m.retain(|_, o| now - o.at <= OFFER_MS);
    let when = clip(when, MAX_WHEN);
    let name = clip(name, MAX_NAME);
    let o = Offer { id: id.clone(), session: session.to_string(), name: if name.is_empty() { name_from(&when) } else { name }, when, steps: clean_steps(&Value::Array(steps)), at: now };
    m.insert(id, o.clone());
    o
}

pub fn is_offer(id: &str) -> bool {
    !id.is_empty() && offers().lock().unwrap().contains_key(id)
}

/// The chat's last job worth keeping (brain.js lastTrail), for save_howto on a later turn. At most 50 chats.
fn last_jobs() -> &'static Mutex<Vec<(String, (String, Vec<Value>))>> {
    static L: OnceLock<Mutex<Vec<(String, (String, Vec<Value>))>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

pub fn keep_last(session: &str, when: &str, steps: &[Value]) {
    let mut l = last_jobs().lock().unwrap();
    l.retain(|(s, _)| s != session);
    l.push((session.to_string(), (when.to_string(), steps.to_vec())));
    if l.len() > 50 {
        l.remove(0);
    }
}

pub fn last_job(session: &str) -> Option<(String, Vec<Value>)> {
    last_jobs().lock().unwrap().iter().find(|(s, _)| s == session).map(|(_, j)| j.clone())
}

pub fn take_offer(id: &str, now: i64) -> Option<Offer> {
    offers().lock().unwrap().remove(id).filter(|o| now - o.at <= OFFER_MS)
}

/// The card shown for an offer: an approval card with the steps, its button "Save how-to".
pub fn card(o: &Offer) -> Value {
    json!({
        "type": "approval", "id": o.id, "sessionId": o.session, "howto": true,
        "text": format!("Save these steps as a how-to, \"{}\"? Next time you ask for a job like this, I'll use them if they fit.", o.name),
        "steps": o.steps.iter().map(|s| s["did"].clone()).collect::<Vec<_>>(),
        "name": o.name, "when": o.when, "button": "Save how-to",
    })
}

/// The card's answer. save keeps it, with the name typed on the card if any.
pub fn answer(data_dir: &Path, cfg: &Value, id: &str, save_it: bool, name: &str, now: i64, new_id: String) -> Value {
    let Some(o) = take_offer(id, now) else { return json!({ "ok": false, "why": "That card is too old now. Ask me to save the steps again." }) };
    if !save_it {
        return json!({ "ok": true, "saved": null });
    }
    let name = if name.trim().is_empty() { o.name.clone() } else { name.trim().to_string() };
    match add(data_dir, &name, &o.when, &Value::Array(o.steps.clone()), now, new_id) {
        Ok(r) => {
            give_meaning(data_dir, cfg, &r);
            json!({ "ok": true, "saved": r })
        }
        Err(e) => json!({ "ok": false, "why": e }),
    }
}

/// brain-turns.js: a saved how-to's meaning, for matching, only when the Memory model is in use anyway (housekeeping
/// on; never started just for this). Made in the background; the how-to is matched by words until it is in.
pub fn give_meaning(data_dir: &Path, cfg: &Value, r: &Value) {
    if !js::truthy(crate::housekeeping::hk_settings(cfg).get("enabled")) {
        return;
    }
    let Some(e) = super::meaning::live(cfg) else { return };
    let text = super::meaning::as_doc(&super::meaning::embed_model(cfg), &format!("{}. {}", js::string_or_empty(r.get("name")), js::string_or_empty(r.get("when"))));
    let (dir, id) = (data_dir.to_path_buf(), js::string_or_empty(r.get("id")));
    let _ = std::thread::Builder::new().name("howto-meaning".into()).spawn(move || {
        if let Some(v) = e(&[text]).and_then(|mut v| v.pop()) {
            set_vec(&dir, &id, &v);
        }
    });
}

/// howtos.js staleVectors: the how-tos with no vector made with the search openings, as (id, the text to embed).
pub fn stale_vectors(data_dir: &Path) -> Vec<(String, String)> {
    load_all(data_dir, 0).iter().filter(|r| !js::truthy(r.get("deleted")) && super::meaning::fresh_vec(r).is_none()).map(|r| (js::string_or_empty(r.get("id")), format!("{}. {}", js::string_or_empty(r.get("name")), js::string_or_empty(r.get("when"))))).collect()
}

/// howtos.js setVec: a how-to's meaning vector, marked as made with the search openings.
pub fn set_vec(data_dir: &Path, id: &str, v: &[f64]) {
    let mut all = load_all(data_dir, 0);
    let Some(r) = all.iter_mut().find(|r| js::string_or_empty(r.get("id")) == id && !js::truthy(r.get("deleted"))) else { return };
    if v.is_empty() {
        return;
    }
    r["vec"] = json!(v);
    r["vp"] = json!(super::meaning::PREFIX_V);
    save(data_dir, &all);
}

/// save_howto: the person asked to keep the steps. This turn's steps if they are worth it, else the chat's last job
/// that was. No repeat needed: they asked.
pub fn save_tool(trail: &[Step], last: Option<&(String, Vec<Value>)>, turn_text: &str) -> Result<(String, Vec<Value>), String> {
    if let Some(steps) = worth_offering(trail) {
        return Ok((general(turn_text), steps));
    }
    last.cloned().ok_or_else(|| format!("There's no finished job with at least {MIN_STEPS} steps in this chat to keep yet. Say so, and that I'll offer a card after the same kind of job works again."))
}

pub const SAVE_SAID: &str = "A card with the steps is in the chat now. Tell the user to press Save how-to on it (they can change the name first). Nothing is saved until they do.";

/// my_howtos.
pub fn list_text(data_dir: &Path, now: i64) -> String {
    let l = list(data_dir, now);
    if l.is_empty() {
        return "No how-tos saved yet. When the same kind of job with a few steps goes well again, I offer a card to save it.".into();
    }
    let rows: Vec<String> = l
        .iter()
        .map(|r| {
            let n = r["steps"].as_array().map_or(0, Vec::len);
            let used = js::number(r.get("used")) as u64;
            let resting = js::number(r.get("misses")) as u64 >= MISSES_TO_REST;
            format!(
                "- {}: {n} steps{}{}",
                js::string_or_empty(r.get("name")),
                if used > 0 { format!(", used {used} time{}", if used == 1 { "" } else { "s" }) } else { String::new() },
                if resting { ", not used lately (didn't fit the last jobs)" } else { "" }
            )
        })
        .collect();
    format!("{} how-to{} (edit or delete them in Settings, Tools and how-tos):\n{}", l.len(), if l.len() == 1 { "" } else { "s" }, rows.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ls-howtos-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn st(tool: &str, did: &str) -> Step {
        Step { tool: tool.into(), did: did.into(), failed: false }
    }

    #[test]
    fn details_become_general_words() {
        assert_eq!(general("Reading C:\\Users\\x\\notes\\todo.txt"), "Reading the path");
        assert_eq!(general("Saving report-2026.csv"), "Saving the file");
        assert_eq!(general("Searching \"quarterly sales\" on https://example.com/a?b=1"), "Searching the given text on the page");
        assert_eq!(general("Mailing bob@example.com about 3 files"), "Mailing the address about a number files");
        assert_eq!(general("Listing ~/Downloads"), "Listing the path");
        assert_eq!(general("Reading a.txt, b.txt and c.txt"), "Reading the file");
        assert_eq!(general("Don't touch it"), "Don't touch it");
    }

    #[test]
    fn a_job_is_offered_only_when_it_repeats() {
        let d = dir("seen");
        let trail = vec![st("list_folder", "Listing ~/Downloads"), st("read_file", "Reading invoice-7.pdf"), st("write_file", "Saving sums.csv")];
        let steps = worth_offering(&trail).expect("three steps of three kinds");
        assert_eq!(steps[1]["did"], json!("Reading the file"));
        assert!(!seen_before(&d, &general("Total up the invoices in my Downloads folder"), &steps, 1));
        // An unrelated job of other kinds doesn't count as a repeat.
        let other = worth_offering(&[st("web_search", "Searching x"), st("fetch_page", "Reading y"), st("calculate", "2+2")]).unwrap();
        assert!(!seen_before(&d, "Find the cheapest flight to Paris", &other, 2));
        // The same kind of job again does, and is used up.
        assert!(seen_before(&d, &general("Total up the invoices in the Downloads folder for March"), &steps, 3));
        assert!(!seen_before(&d, &general("Total up the invoices in the Downloads folder for April"), &steps, 4));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn short_or_one_kind_or_failed_jobs_are_not_worth_a_how_to() {
        assert!(worth_offering(&[st("read_file", "a"), st("write_file", "b")]).is_none());
        assert!(worth_offering(&[st("read_file", "a"), st("read_file", "b"), st("read_file", "c")]).is_none());
        let mut t = vec![st("read_file", "a"), st("write_file", "b"), st("list_folder", "c")];
        t.push(Step { tool: "run_command".into(), did: "x".into(), failed: true });
        assert!(worth_offering(&t).is_none());
        assert!(trail_step("remember", "Remembering", "ok").is_none());
        assert!(trail_step("read_file", "Reading", "Error: no such file").unwrap().failed);
    }

    #[test]
    fn a_how_to_comes_back_only_on_a_close_match_and_rests_after_misses() {
        let d = dir("match");
        let steps = json!([{ "tool": "list_folder", "did": "Listing the path" }, { "tool": "read_file", "did": "Reading the file" }, { "tool": "write_file", "did": "Saving the file" }]);
        let r = add(&d, "", &general("Total up the invoices in my Downloads folder"), &steps, 1, "h1".into()).unwrap();
        assert_eq!(r["name"], json!("Total up the invoices in my Downloads folder"));
        // Two shared words isn't enough (Bob brought it back on these).
        assert!(find_match(&d, "What's in my Downloads folder?", 2).is_none());
        assert!(find_match(&d, "Write a poem about invoices", 2).is_none());
        let m = find_match(&d, "Can you total up the invoices in Downloads again?", 2).expect("a close match");
        assert!(prompt(&m, "Sam").contains("Use it only if it fits"));
        // Brought back twice with none of its tools used: it rests.
        after_use(&d, "h1", &["web_search".into()], 3);
        assert!(find_match(&d, "total up the invoices in Downloads", 4).is_some());
        after_use(&d, "h1", &[], 5);
        assert!(find_match(&d, "total up the invoices in Downloads", 6).is_none());
        assert!(list_text(&d, 6).contains("not used lately"));
        // An edit brings it back.
        edit(&d, "h1", &json!({ "name": "Invoice totals" }), 7).unwrap();
        assert!(find_match(&d, "total up the invoices in Downloads", 8).is_some());
        after_use(&d, "h1", &["read_file".into()], 9);
        assert!(list_text(&d, 9).contains("used 1 time"));
        assert!(remove(&d, "h1", 10));
        assert!(find_match(&d, "total up the invoices in Downloads", 11).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_card_saves_only_on_its_answer() {
        let d = dir("card");
        let steps = vec![json!({ "tool": "read_file", "did": "Reading the file" }), json!({ "tool": "write_file", "did": "Saving the file" }), json!({ "tool": "list_folder", "did": "Listing the path" })];
        let o = offer("o1".into(), "main", "Tidy the notes folder", steps.clone(), "", 100);
        assert_eq!(card(&o)["button"], json!("Save how-to"));
        assert_eq!(answer(&d, &json!({}), "o1", false, "", 200, "x".into())["saved"], Value::Null);
        assert!(list(&d, 200).is_empty());
        offer("o2".into(), "main", "Tidy the notes folder", steps.clone(), "", 100);
        assert_eq!(answer(&d, &json!({}), "o2", true, "", 100 + OFFER_MS + 1, "x".into())["ok"], json!(false), "too old");
        offer("o3".into(), "main", "Tidy the notes folder", steps, "", 100);
        let a = answer(&d, &json!({}), "o3", true, "Notes tidy", 200, "h3".into());
        assert_eq!(a["saved"]["name"], json!("Notes tidy"));
        assert!(covered(&d, "Tidy the notes folder", 300));
        let _ = std::fs::remove_dir_all(&d);
    }
}
