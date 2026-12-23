// The Playground's Best answers (lab-best.js): a bigger brain judges, a smaller one learns from its own best answers.
// The small brain answers each question several times, the big one scores every answer (or a checker marks a short
// exact answer), and then it is taught its best answers ("best"), leans toward the better of each pair ("pairs", DPO),
// or both. "Teach only these parts" puts the change only on the experts or blocks an fNRI scan or a saved parts list
// names (lab_watch.rs). Some questions are held back: never taught, asked before and after.
//
// Answering and judging always run here (they're chats on Lab servers, streamed with a connect limit and the /health
// check while the engine is quiet; Node's whole-request ten minutes is not kept). Teaching runs here when the brain
// fits the card (the Trainer pack, lab_teach.rs); otherwise the best answers are saved as a Teach it Forge plan with
// caps at 0. Nothing is rented from this page. GET /api/lab/best is lab_view.rs get_best.

use crate::agent::jsre;
use crate::js::{self, get, truthy};
use crate::lab::{lab_brains, lab_dir, lab_models_dir};
use crate::lab_cut::Signal;
use crate::lab_jobs::{body, slug_of, write_json};
use crate::lab_play::{page_log, reply, run_job, stream_chat, Ctx, Spec};
use crate::lab_run::{card_check, child_env, preflight, start_server, Log, Serve};
use crate::lab_teach::{self as teach, Run, TeachPlan};
use crate::lab_view::{inspect, tool};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::cell::Cell;
use std::path::{Path, PathBuf};

pub const ANSWERS: [u64; 3] = [2, 4, 8];
pub const ANSWERS_DEFAULT: u64 = 4;
pub const LIMITS: [u64; 5] = [50, 100, 200, 500, 1000];
pub const LIMIT_DEFAULT: u64 = 200;
const WAYS: [&str; 3] = ["best", "pairs", "both"];
/// Out of 10: a best answer below this isn't taught.
pub const GOOD: f64 = 6.0;
/// Points between the better and the worse answer for a pair to count.
pub const GAP: f64 = 2.0;
const HOLD_SHARE: f64 = 0.1;
const HOLD_MIN: usize = 5;
const HOLD_MAX: usize = 40;
pub const MAX_TARGETS: usize = 20000;
const TARGETS_FORMAT: &str = "bob-fnri-targets";
const ANSWER_TOKENS: u64 = 400;
const TEMP: f64 = 0.8;

fn best_dir(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("best")
}

fn brain_of(b: &Brain, cfg: &Value, id: Option<&Value>) -> Option<Value> {
    let want = match id {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    lab_brains(cfg, &b.machine).into_iter().find(|x| js::string(x.get("id")) == want)
}

fn facts(brain: &Value) -> Option<Map<String, Value>> {
    inspect(brain).ok().flatten()
}

fn fnum(f: &Option<Map<String, Value>>, k: &str) -> f64 {
    let n = js::number(f.as_ref().and_then(|f| f.get(k)));
    if n.is_nan() {
        0.0
    } else {
        n
    }
}

fn nt(f: f64) -> String {
    js::num_text(f)
}

/// `String(v ?? '')`.
fn text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    }
}

// ---------------------------------------------------------------- questions

/// One question: the conversation up to the last answer, and that answer as the key.
#[derive(Clone)]
pub struct Question {
    pub messages: Vec<Value>,
    pub key: String,
}

impl Question {
    fn last(&self) -> String {
        js::string(self.messages.last().and_then(|m| m.get("content")))
    }
}

/// readQuestions: the lesson formats Teach it reads, but only the question is kept; its own answer becomes the key.
pub fn read_questions(file: &Path, limit: usize) -> Vec<Question> {
    let mut out = vec![];
    let Ok(bytes) = std::fs::read(file) else { return out };
    let all = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
    let role = |m: &Value| -> String {
        if truthy(m.get("role")) {
            return js::string(m.get("role"));
        }
        let from = text(m.get("from"));
        match from.as_str() {
            "human" => "user".into(),
            "gpt" => "assistant".into(),
            "system" => "system".into(),
            _ => from,
        }
    };
    let content = |m: &Value| text(m.get("content").filter(|v| !v.is_null()).or_else(|| m.get("value").filter(|v| !v.is_null())));
    for line in all.split('\n') {
        if out.len() >= limit {
            break;
        }
        if js::trim(line).is_empty() {
            continue;
        }
        let Ok(j) = serde_json::from_str::<Value>(line) else { continue };
        if !j.is_object() {
            continue;
        }
        let (mut msgs, mut key): (Vec<Value>, String) = (vec![], String::new());
        let list = if truthy(j.get("messages")) { j.get("messages") } else { j.get("conversations") };
        if let Some(list) = list.and_then(Value::as_array) {
            let norm: Vec<Value> = list
                .iter()
                .filter(|m| m.is_object())
                .map(|m| json!({ "role": role(m), "content": content(m) }))
                .filter(|m| ["system", "user", "assistant"].iter().any(|r| m["role"] == *r))
                .collect();
            match norm.iter().rposition(|m| m["role"] == "assistant") {
                Some(last) => {
                    key = js::string(norm[last].get("content"));
                    msgs = norm[..last].to_vec();
                }
                None => msgs = norm,
            }
        } else if ["prompt", "question", "instruction"].iter().any(|k| truthy(j.get(*k))) {
            let first = ["prompt", "question", "instruction"].iter().find_map(|k| j.get(*k).filter(|v| truthy(Some(v)))).unwrap();
            let mut q = js::string(Some(first));
            if truthy(j.get("input")) {
                q.push_str(&format!("\n\n{}", js::string(j.get("input"))));
            }
            msgs = vec![json!({ "role": "user", "content": q })];
            key = text(["completion", "answer", "output"].iter().find_map(|k| j.get(*k).filter(|v| !v.is_null())));
        }
        let ok = msgs.last().is_some_and(|m| m["role"] == "user" && !js::trim(&js::string(m.get("content"))).is_empty());
        if !ok {
            continue;
        }
        out.push(Question { messages: msgs, key: js::trim(&key).to_string() });
    }
    out
}

/// holdBack: held-back questions, spread evenly through the list, never taught.
pub fn hold_back(n: usize) -> Vec<usize> {
    let k = HOLD_MIN.max(HOLD_MAX.min(js::round(n as f64 * HOLD_SHARE) as usize));
    if n < 2 * HOLD_MIN {
        return vec![];
    }
    let step = n as f64 / k as f64;
    let mut out: Vec<usize> = vec![];
    for i in 0..k {
        let x = (i as f64 * step + step / 2.0).floor() as usize;
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

// ---------------------------------------------------------------- the checker

fn norm(s: &str) -> String {
    let s = s.to_lowercase();
    let s = jsre::replace("[*_`\"'\u{201c}\u{201d}\u{2018}\u{2019}]", "g", &s, "");
    js::trim(&jsre::replace(r"\s+", "g", &s, " ")).to_string()
}

fn plain(s: &str) -> String {
    let s = jsre::replace(r"<think>[\s\S]*?<\/think>", "g", s, " ");
    let s = jsre::replace_js(r"\\(?:text|mathrm|mathbf)\{([^{}]*)\}", "g", &s, "$1");
    jsre::replace(r"\$+", "g", &s, " ")
}

/// `s.split(re)` for a pattern with no groups.
fn split(src: &str, flags: &str, s: &str) -> Vec<String> {
    let re = jsre::js(src, flags);
    let mut out = vec![];
    let mut at = 0;
    for m in re.find_iter(s).flatten() {
        out.push(s[at..m.start()].to_string());
        at = m.end();
    }
    out.push(s[at..].to_string());
    out
}

fn final_part(s: &str) -> String {
    let t = plain(s);
    if let Some(last) = jsre::all(r"\\boxed\{([^{}]*)\}", "g", &t).pop() {
        return last.get(1).cloned().flatten().map(|x| x.1).unwrap_or_default();
    }
    if let Some(last) = jsre::all(r"(?:final answer|answer)\s*(?:is|:)[\s*_:]*([^\n]*[a-z0-9][^\n]*)", "gi", &t).pop() {
        return last.get(1).cloned().flatten().map(|x| x.1).unwrap_or_default();
    }
    split(r"(?<=[.!?])\s+|\n+", "", &norm(&t))
        .into_iter()
        .map(|x| js::trim(&x).to_string())
        .filter(|x| jsre::test("[a-z0-9]", "", x))
        .last()
        .unwrap_or_default()
}

const NUM: &str = r"-?\d[\d,]*(?:\.\d+)?";
const TIME: &str = r"\b\d{1,2}:\d{2}\b";

fn nums(s: &str) -> Vec<f64> {
    let f = jsre::replace(TIME, "g", &norm(s), " ");
    jsre::all(NUM, "g", &f).into_iter().filter_map(|m| m[0].as_ref().map(|x| js::str_number(&x.1.replace(',', "")))).filter(|n| n.is_finite()).collect()
}

fn no_lead_zero(t: &str) -> String {
    jsre::replace(r"^0(?=\d:)", "", t, "")
}

/// A final value: a time, a list in its order, or one number.
#[derive(Debug, PartialEq)]
enum Val {
    Time(String),
    List(Vec<f64>),
    Num(f64),
}

fn value_of(s: &str) -> Option<Val> {
    let f = norm(&final_part(s));
    if let Some(last) = jsre::all(TIME, "g", &f).pop() {
        return Some(Val::Time(no_lead_zero(&last[0].as_ref().unwrap().1)));
    }
    let n = nums(&f);
    let tail = split(r"\b(?:is|are|=)\b|:", "", &jsre::replace(r"[.!?]+$", "", &f, "")).pop().unwrap_or_default();
    if n.len() > 1 && jsre::test("^[\\s\\d.,;:\\-\u{2013}and]*$", "", &tail) {
        return Some(Val::List(n));
    }
    n.last().map(|x| Val::Num(*x))
}

fn short_key(k: &str) -> bool {
    jsre::test(r"^-?\d[\d,]*(\.\d+)?$", "", k) || (js::len16(k) <= 24 && k.split(' ').count() <= 3)
}

fn ends_on_value(t: &str) -> bool {
    let w: Vec<String> = jsre::replace(r"[.!?]+$", "", &norm(t), "").split(' ').map(str::to_string).collect();
    w.len() <= 12 && jsre::test(r"\d", "", &w[w.len().saturating_sub(2)..].join(" "))
}

fn value_key(key: &str) -> Option<Val> {
    let t = plain(key);
    if jsre::test(r"\\boxed\{|(?:final answer|answer)\s*(?:is|:)", "i", &t) || short_key(&norm(&t)) || ends_on_value(&t) {
        value_of(key)
    } else {
        None
    }
}

/// checkable: a key the checker can mark without the judge.
pub fn checkable(key: &str) -> bool {
    let k = norm(key);
    !k.is_empty() && (short_key(&k) || value_key(key).is_some())
}

/// checkAnswer: 10 or 0, the final value (or the short key's words) compared.
pub fn check_answer(answer: &str, key: &str) -> f64 {
    let hit = match value_key(key) {
        Some(v) => {
            let f = norm(&final_part(answer));
            match v {
                Val::Time(t) => jsre::all(TIME, "g", &f).iter().any(|m| no_lead_zero(&m[0].as_ref().unwrap().1) == t),
                Val::List(l) => {
                    let got = nums(&f);
                    (0..got.len()).any(|i| l.iter().enumerate().all(|(j, n)| got.get(i + j).is_some_and(|g| (g - n).abs() < 1e-9)))
                }
                Val::Num(n) => nums(&f).iter().any(|g| (g - n).abs() < 1e-9),
            }
        }
        None => {
            let (k, a) = (norm(key), norm(&plain(answer)));
            regex::Regex::new(&format!("(^|[^a-z0-9]){}([^a-z0-9]|$)", regex::escape(&k))).is_ok_and(|re| re.is_match(&a))
        }
    };
    if hit {
        10.0
    } else {
        0.0
    }
}

// ---------------------------------------------------------------- the judge

/// judgeMessages: every answer to one question in one go, so the scores are comparable.
pub fn judge_messages(q: &Question, answers: &[String], key: &str) -> Vec<Value> {
    let ask: Vec<String> = q
        .messages
        .iter()
        .map(|m| {
            let who = match m["role"].as_str() {
                Some("user") => "Question",
                Some("assistant") => "Earlier answer",
                _ => "Instructions",
            };
            format!("{who}: {}", js::string(m.get("content")))
        })
        .collect();
    let known = if key.is_empty() { String::new() } else { format!("A known good answer, for reference:\n{key}\n\n") };
    let list: Vec<String> = answers.iter().enumerate().map(|(i, a)| format!("Answer {}:\n{a}", i + 1)).collect();
    vec![
        json!({ "role": "system", "content": "You grade answers. Judge each answer on its own against the question (and the known good answer, if one is given), never against the other answers. Use this scale: 10 = fully correct and clear; 7 = correct with a small slip (a wrong tense, a loose word, a step skipped); 4 = partly right; 1 = wrong; 0 = no answer. Two answers that are equally correct get the same score, however differently they are worded. A wrong answer scores low however well it is written; length is not a virtue. Reply with only JSON: {\"scores\": [n, n, ...]}, one score per answer, in order." }),
        json!({ "role": "user", "content": format!("{}\n\n{known}{}\n\nScore all {} answers.", ask.join("\n\n"), list.join("\n\n"), answers.len()) }),
    ]
}

/// parseScores: the judge's JSON, else its first n numbers; None when it can't be read.
pub fn parse_scores(t: &str, n: usize) -> Option<Vec<f64>> {
    let t = jsre::replace(r"<think>[\s\S]*?<\/think>", "g", t, "");
    let mut list: Option<Vec<f64>> = None;
    if let Some(m) = jsre::first(r"\{[\s\S]*\}", "", &t) {
        if let Ok(j) = serde_json::from_str::<Value>(&m[0].as_ref().unwrap().1) {
            if let Some(a) = j.get("scores").and_then(Value::as_array) {
                list = Some(a.iter().map(|x| js::number(Some(x))).collect());
            }
        }
    }
    if list.is_none() {
        let all: Vec<f64> = jsre::all(r"-?\d+(?:\.\d+)?", "g", &t).into_iter().map(|m| js::str_number(&m[0].as_ref().unwrap().1)).collect();
        if all.len() >= n {
            list = Some(all[..n].to_vec());
        }
    }
    let list = list?;
    if list.len() < n || list[..n].iter().any(|x| !x.is_finite()) {
        return None;
    }
    Some(list[..n].iter().map(|x| x.clamp(0.0, 10.0)).collect())
}

/// steadyScores: answers that are the same word for word are judged once; the list is judged in order and reversed,
/// and the two scores averaged.
pub fn steady_scores(ask: &mut dyn FnMut(&[String]) -> Result<Option<Vec<f64>>, String>, list: &[String]) -> Result<Option<Vec<f64>>, String> {
    let key = |a: &str| jsre::replace(r"\s+", "g", js::trim(a), " ").to_lowercase();
    let mut uniq: Vec<String> = vec![];
    let at: Vec<usize> = list
        .iter()
        .map(|a| match uniq.iter().position(|u| key(u) == key(a)) {
            Some(i) => i,
            None => {
                uniq.push(a.clone());
                uniq.len() - 1
            }
        })
        .collect();
    let one = ask(&uniq)?;
    let two = if uniq.len() > 1 {
        let rev: Vec<String> = uniq.iter().rev().cloned().collect();
        ask(&rev)?.map(|mut x| {
            x.reverse();
            x
        })
    } else {
        None
    };
    let both = match (one, two) {
        (Some(a), Some(b)) => Some(a.iter().enumerate().map(|(i, x)| js::round(((x + b.get(i).copied().unwrap_or(f64::NAN)) / 2.0) * 10.0) / 10.0).collect::<Vec<_>>()),
        (a, b) => a.or(b),
    };
    Ok(both.map(|b| at.iter().map(|i| b.get(*i).copied().unwrap_or(f64::NAN)).collect()))
}

/// pick: which answer is taught, and which pair counts.
pub struct Pick {
    pub best: usize,
    pub worst: usize,
    pub good: bool,
    pub pair: bool,
}

pub fn pick(scores: &[f64]) -> Pick {
    let (mut hi, mut lo) = (0, 0);
    for (i, s) in scores.iter().enumerate() {
        if *s > scores[hi] {
            hi = i;
        }
        if *s < scores[lo] {
            lo = i;
        }
    }
    let good = scores[hi] >= GOOD;
    Pick { best: hi, worst: lo, good, pair: hi != lo && scores[hi] - scores[lo] >= GAP && good }
}

// ---------------------------------------------------------------- parts to teach

fn targets_folder(cfg: &Value, brain: &Value) -> PathBuf {
    crate::lab_watch::brain_dir(cfg, brain)
}

/// listTargetFiles: the parts lists saved from the fNRI viewer, newest first.
pub fn list_target_files(cfg: &Value, brain: &Value) -> Vec<Value> {
    let dir = targets_folder(cfg, brain);
    let mut names: Vec<String> = std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    names.sort();
    let mut out: Vec<Value> = names
        .into_iter()
        .filter(|f| jsre::test(r"^targets-.+\.json$", "", f))
        .filter_map(|f| {
            let j = js::read_json_strict(&dir.join(&f))?;
            if j.get("format") != Some(&json!(TARGETS_FORMAT)) || !j.get("targets").is_some_and(Value::is_array) {
                return None;
            }
            let at = js::number(j.get("at"));
            Some(json!({
                "id": jsre::replace(r"^targets-|\.json$", "g", &f, ""), "label": js::slice(&text(j.get("label").filter(|v| truthy(Some(v)))), 120), "why": text(j.get("why").filter(|v| truthy(Some(v)))),
                "count": j["targets"].as_array().map_or(0, Vec::len), "at": js::num(if at.is_finite() { at } else { 0.0 }),
            }))
        })
        .collect();
    out.sort_by(|a, b| js::number(b.get("at")).partial_cmp(&js::number(a.get("at"))).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// cleanTargets: known kinds, whole numbers in range, each part once.
pub fn clean_targets(list: &Value, layers: f64, experts: f64) -> Result<Vec<Value>, String> {
    let Some(list) = list.as_array() else { return Err("The parts come as a list.".into()) };
    if list.len() > MAX_TARGETS {
        return Err(format!("That's more than {} parts.", crate::lab_plans::grouped(MAX_TARGETS as f64)));
    }
    let mut seen: Vec<(String, Value)> = vec![];
    for t in list {
        let kind = text(t.get("kind").filter(|v| truthy(Some(v))));
        let layer = js::number(t.get("layer"));
        let part = kind == "expert" || kind == "head";
        let index = if part { js::number(t.get("index")) } else { 0.0 };
        let int = |x: f64| x.is_finite() && x.fract() == 0.0;
        if !["expert", "head", "attn", "ffn"].contains(&kind.as_str()) {
            return Err("A part is an expert, a head, a floor's attention or a floor's feed-forward block.".into());
        }
        if !int(layer) || layer < 0.0 || (layers != 0.0 && layer >= layers) {
            return Err(format!("This brain has floors 1 to {}.", nt(layers)));
        }
        if kind == "expert" && (experts == 0.0 || !int(index) || index < 0.0 || index >= experts) {
            return Err(if experts != 0.0 { format!("This brain has experts 0 to {}.", nt(experts - 1.0)) } else { "This brain has no experts.".into() });
        }
        if !int(index) || index < 0.0 || index > 4096.0 {
            return Err("That head number isn't one.".into());
        }
        let key = format!("{kind}:{}:{}", nt(layer), nt(index));
        let v = json!({ "kind": kind, "layer": js::num(layer), "index": js::num(index) });
        match seen.iter_mut().find(|(k, _)| *k == key) {
            Some(x) => x.1 = v,
            None => seen.push((key, v)),
        }
    }
    Ok(seen.into_iter().map(|(_, v)| v).collect())
}

/// resolveTargets: { kind: 'none' } | { kind: 'file', id } | { kind: 'skill', recording, skill }.
pub fn resolve_targets(b: &Brain, cfg: &Value, learner: Option<&Value>, t: Option<&Value>) -> Result<(Option<Vec<Value>>, String), String> {
    let Some(t) = t.filter(|t| truthy(Some(t)) && truthy(t.get("kind")) && t.get("kind") != Some(&json!("none"))) else { return Ok((None, String::new())) };
    let brain = brain_of(b, cfg, learner).ok_or("Pick the brain that learns first.")?;
    let f = facts(&brain);
    let (layers, experts) = (fnum(&f, "layers"), fnum(&f, "experts"));
    match t["kind"].as_str() {
        Some("file") => {
            let j = js::read_json_strict(&targets_folder(cfg, &brain).join(format!("targets-{}.json", slug_of(t.get("id"))))).unwrap_or(Value::Null);
            if j.get("format") != Some(&json!(TARGETS_FORMAT)) {
                return Err("That parts list isn't here any more.".into());
            }
            let other = |k: &str, mine: f64| truthy(j.pointer(&format!("/brain/{k}"))) && mine != 0.0 && js::number(j.pointer(&format!("/brain/{k}"))) != mine;
            if other("layers", layers) || other("experts", experts) {
                return Err("That parts list was made for a brain of another shape.".into());
            }
            let label = if truthy(j.get("label")) { js::string(j.get("label")) } else { "a saved parts list".into() };
            Ok((Some(clean_targets(&j["targets"], layers, experts)?), label))
        }
        Some("skill") => {
            let rec = crate::lab_watch::read_recording(b, &json!({ "brain": brain["id"], "id": text(t.get("recording").filter(|v| truthy(Some(v)))) }))?;
            if truthy(rec.pointer("/brain/kind")) && rec.pointer("/brain/kind") != Some(&json!("experts")) {
                return Err("That scan shows heads or neurons, not experts. Save a parts list from it in fNRI and pick that.".into());
            }
            let want = text(t.get("skill").filter(|v| truthy(Some(v))));
            let skills = rec["skills"].as_array().cloned().unwrap_or_default();
            let s = skills.iter().position(|x| js::string(x.get("id")) == want).ok_or("That skill isn't in the scan.")?;
            let sp = crate::lab_watch::specialise(&rec);
            let mut list = vec![];
            for (layer, row) in sp.top.iter().enumerate() {
                for (index, top) in row.iter().enumerate() {
                    if *top == s as i64 {
                        list.push(json!({ "kind": "expert", "layer": layer, "index": index }));
                    }
                }
            }
            let label = js::string(skills[s].get("label"));
            if list.is_empty() {
                return Err(format!("No expert leans to {label} in that scan. Ask it more of that skill's questions in fNRI first."));
            }
            Ok((Some(clean_targets(&Value::Array(list), layers, experts)?), format!("the experts that lean to {label}")))
        }
        _ => Err("Pick which parts to teach.".into()),
    }
}

// ---------------------------------------------------------------- the plan

/// Words a second, roughly, on a card.
fn tps_of(gb: f64) -> f64 {
    let g = if gb == 0.0 || gb.is_nan() { 4.0 } else { gb };
    4f64.max(120f64.min(js::round(480.0 / 1f64.max(g))))
}

/// What planBest works out: the page's view, Teach it's plan, and the questions' own facts.
pub(crate) struct BestPlan {
    pub view: Value,
    pub teach: TeachPlan,
}

fn family(f: &Option<Map<String, Value>>) -> String {
    let a = text(f.as_ref().and_then(|f| f.get("arch")).filter(|v| truthy(Some(v))));
    jsre::replace(r"\d+$", "", &jsre::replace("moe$|_moe$", "i", &a, ""), "")
}

/// planBest.
pub(crate) fn plan_best(b: &Brain, c: &Value) -> BestPlan {
    let cfg = b.cfg();
    let learner = brain_of(b, &cfg, get(c, "learner"));
    let judge = brain_of(b, &cfg, get(c, "judge"));
    let a = js::number(get(c, "answers"));
    let answers = ANSWERS.iter().copied().find(|x| *x as f64 == a).unwrap_or(ANSWERS_DEFAULT);
    let l = js::number(get(c, "limit"));
    let limit = LIMITS.iter().copied().find(|x| *x as f64 == l).unwrap_or(LIMIT_DEFAULT);
    let way = js::str_in(get(c, "way"), &WAYS).unwrap_or("best");
    let rescue = get(c, "rescue") != Some(&json!(false));
    let use_key = get(c, "key") != Some(&json!(false));
    let weights = if truthy(get(c, "weights").and_then(|w| w.get("kind"))) { c["weights"].clone() } else { json!({ "kind": "lab", "id": text(get(c, "learner").filter(|v| truthy(Some(v)))) }) };
    let parts = get(c, "targets").is_some_and(|t| truthy(t.get("kind")) && t.get("kind") != Some(&json!("none")));
    let questions = get(c, "questions").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({}));
    let mut ask = json!({ "name": get(c, "name").cloned().unwrap_or(Value::Null), "brain": weights, "lessons": questions, "where": get(c, "where").cloned().unwrap_or(Value::Null), "direct": parts });
    if ask["name"].is_null() {
        ask.as_object_mut().unwrap().remove("name");
    }
    let t = teach::plan_teach(b, &ask);
    let mut problems: Vec<String> = t.problems.iter().filter(|x| !jsre::test(r"Pick the lessons|lesson set isn't here|\.jsonl lesson file", "", x)).cloned().collect();
    let mut notes: Vec<String> = t.notes.iter().filter(|x| !jsre::test("teacher's odds", "", x)).cloned().collect();
    let qs = teach::read_lesson_source(&cfg, &questions);
    if let Some(p) = qs["problems"].as_array().and_then(|a| a.first()) {
        problems.push(jsre::replace("lessons|lesson file", "g", &js::string(Some(p)), "questions"));
    }
    let (mut lf, mut jf) = (None, None);
    match &learner {
        None => problems.push("Pick the brain that learns. It answers from its running file here.".into()),
        Some(x) => lf = facts(x),
    }
    match &judge {
        None => problems.push("Pick the brain that judges. A bigger brain from the same family judges best.".into()),
        Some(x) => jf = facts(x),
    }
    let name_of = |x: &Option<Value>| x.as_ref().map(|v| js::string(v.get("name"))).unwrap_or_default();
    if let (Some(lx), Some(jx)) = (&learner, &judge) {
        if lx["id"] == jx["id"] {
            problems.push("A brain can't judge itself. Pick a bigger one to judge.".into());
        }
    }
    if lf.is_some() && jf.is_some() {
        let (ln, jn) = (name_of(&learner), name_of(&judge));
        if fnum(&jf, "paramsB") <= fnum(&lf, "paramsB") {
            problems.push(format!("{jn} isn't bigger than {ln}. A judge has to know more than the brain it judges, or it can't tell the answers apart."));
        }
        let (fl, fj) = (family(&lf), family(&jf));
        let fam = |x: &Option<Value>| text(x.as_ref().and_then(|v| v.get("family")).filter(|v| truthy(Some(v))));
        if !fl.is_empty() && !fj.is_empty() && fl != fj && fam(&learner) != fam(&judge) {
            notes.push(format!("{jn} is from another family than {ln}. It can still judge, but one from the same family knows best what {ln} is aiming for."));
        }
    }
    let mut targets = Value::Null;
    match resolve_targets(b, &cfg, get(c, "learner"), get(c, "targets")) {
        Ok((Some(list), label)) => {
            let experts = list.iter().filter(|x| x["kind"] == "expert").count();
            targets = json!({ "count": list.len(), "label": label, "experts": experts });
        }
        Ok((None, _)) => {}
        Err(e) => problems.push(e),
    }
    if !targets.is_null() {
        let n = targets["count"].as_u64().unwrap_or(0) as usize;
        notes.push(format!("Only {} are taught ({} part{}); the rest of the brain stays frozen. Bob changes those weights themselves, one expert at a time even where the full weights keep a layer's experts packed together, so the brain is worked on at 16-bit. If a listed part isn't in the full weights, the result says how many were skipped.", js::string(targets.get("label")), crate::lab_plans::grouped(n as f64), if n == 1 { "" } else { "s" }));
    }
    if t.where_ == "rented" {
        if way != "best" {
            problems.push("The Forge learns from best answers only for now. Better and worse pairs are taught here, on a brain that fits the card.".into());
        }
        if !targets.is_null() {
            problems.push("Teaching only some parts is done here for now, on a brain that fits the card. The Forge teaches the whole brain.".into());
        }
    }
    let count = js::number(qs.get("count"));
    let n = (limit as f64).min(if count != 0.0 && count.is_finite() { count } else { limit as f64 }) as usize;
    let held = hold_back(n).len();
    let taught = n - held;
    let answer_s = ((n as u64 * answers + held as u64 * 2) as f64) * (ANSWER_TOKENS as f64 * 0.6) / tps_of(fnum(&lf, "sizeGB"));
    let judge_s = (n as f64) * ((answers * 15 + 40) as f64) / tps_of(fnum(&jf, "sizeGB")) + n as f64 * 4.0;
    let minutes = 1f64.max(js::round((answer_s + judge_s) / 60.0));
    let teach_hours = if t.where_ == "here" {
        let mult = match way {
            "pairs" => 3.0,
            "both" => 4.0,
            _ => 1.0,
        };
        let p = js::number(t.brain.get("paramsB"));
        js::num(0.1f64.max(js::round(((taught as f64 * mult) / teach::lessons_per_hour(if p.is_nan() { 0.0 } else { p })) * 10.0) / 10.0))
    } else {
        Value::Null
    };
    if let Some(jx) = &judge {
        let jn = js::string(jx.get("name"));
        notes.push(match crate::lab_plus::judge_trust(&cfg, &js::string(jx.get("id"))) {
            Some(tr) => format!("Checked against your own picks: {}", text(tr.get("line"))),
            None => format!("{jn} hasn't been checked against your own picks yet. Test, Taste test, Check the judge shows how far to trust it."),
        });
    }
    let card = js::number(get(&cfg, "gpuVramGB"));
    if jf.is_some() && fnum(&jf, "sizeGB") > (if card != 0.0 && card.is_finite() { card } else { 99.0 }) {
        notes.push(format!("{} is bigger than the card, so part of it runs from RAM while it judges: slower, the same scores.", name_of(&judge)));
    }
    notes.push(format!("Of {n} questions, {held} are held back: never taught, asked before and after, so you see whether it really got better and didn't just learn the test."));
    if rescue {
        let ln = learner.as_ref().map(|x| js::string(x.get("name"))).filter(|s| !s.is_empty()).unwrap_or_else(|| "its".into());
        let jn = judge.as_ref().map(|x| js::string(x.get("name"))).filter(|s| !s.is_empty()).unwrap_or_else(|| "the judge".into());
        notes.push(format!("When none of {ln} answers scores {} or more, {jn} writes its own answer for that question instead, and that's taught.", nt(GOOD)));
    }
    let mut uniq: Vec<String> = vec![];
    for p in problems {
        if !uniq.contains(&p) {
            uniq.push(p);
        }
    }
    let side = |x: &Option<Value>, f: &Option<Map<String, Value>>| x.as_ref().map(|v| json!({ "id": v["id"], "name": v["name"], "sizeGB": js::num(fnum(f, "sizeGB")) })).unwrap_or(Value::Null);
    let view = json!({
        "name": t.name, "slug": t.slug, "learner": side(&learner, &lf), "judge": side(&judge, &jf), "weights": t.brain,
        "questions": { "name": qs["name"], "count": n, "held": held }, "answers": answers, "way": way, "rescue": rescue, "key": use_key, "targets": targets,
        "where": t.where_, "fit": t.fit, "trainer": t.trainer, "disk": t.disk, "minutes": js::num(minutes), "teachHours": teach_hours, "problems": uniq, "notes": notes,
    });
    BestPlan { view, teach: t }
}

// ---------------------------------------------------------------- the job

/// sample: one chat at a set temperature, thinking off (the answer is what's judged). Streamed with a connect limit.
pub fn sample(port: u16, messages: &[Value], temperature: f64, seed: u64, max_tokens: u64, stop: &Signal) -> Result<String, String> {
    let body = json!({ "messages": messages, "temperature": js::num(temperature), "seed": seed, "max_tokens": max_tokens, "chat_template_kwargs": { "enable_thinking": false } });
    let (status, _, content, _) = stream_chat(port, body, stop)?;
    if status != 200 {
        return Err(format!("The engine answered {status}."));
    }
    Ok(js::trim(&jsre::replace(r"<think>[\s\S]*?<\/think>", "g", &content, "")).to_string())
}

fn jsonl(f: &Path, rows: &[Value]) -> Result<(), String> {
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let mut s: String = rows.iter().map(|r| r.to_string()).collect::<Vec<_>>().join("\n");
    if !rows.is_empty() {
        s.push('\n');
    }
    std::fs::write(f, s).map_err(|e| e.to_string())
}

/// startBest.
pub fn start_best(b: &Brain, c: &Value, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let p = plan_best(b, c);
    if let Some(e) = p.view["problems"].as_array().and_then(|a| a.first()) {
        return Err(js::string(Some(e)));
    }
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let v = &p.view;
    let here = v["where"] == "here";
    let learner = brain_of(b, &cfg, v.pointer("/learner/id")).ok_or("Pick the brain that learns first.")?;
    let judge = brain_of(b, &cfg, v.pointer("/judge/id")).ok_or("Pick the brain that judges. A bigger brain from the same family judges best.")?;
    let targets = resolve_targets(b, &cfg, Some(&learner["id"]), get(c, "targets"))?.0;
    let (ln, jn) = (js::string(learner.get("name")), js::string(judge.get("name")));
    let way = js::string(v.get("way"));
    let mut steps = vec![
        ("questions".to_string(), format!("Read the questions ({})", js::string(v.pointer("/questions/name")))),
        ("answers".into(), format!("{ln} answers each {} times", js::string(v.get("answers")))),
        ("judge".into(), format!("{jn} judges every answer")),
    ];
    if here {
        let what = match way.as_str() {
            "pairs" => "the better-or-worse pairs",
            "both" => "the best answers, then the pairs",
            _ => "the best answers",
        };
        let hours = if truthy(v.get("teachHours")) { format!(" (about {} h)", js::string(v.get("teachHours"))) } else { String::new() };
        steps.push(("teach".into(), format!("Teach {what}{hours}")));
        steps.push(("fold".into(), "Fold it into a new brain file".into()));
        steps.push(("after".into(), "Ask the held-back questions again, and the Quick quiz".into()));
    } else {
        steps.push(("plan".into(), "Save the best answers as a Forge plan".into()));
    }
    let mut spec = Spec::new("best", js::string(v.get("name")), learner["id"].clone(), learner["name"].clone(), steps);
    spec.stopped = "You stopped it. The answers and scores so far are kept in the Lab's folder; nothing was put into Bob.".into();
    let weights = if truthy(get(c, "weights").and_then(|w| w.get("kind"))) { c["weights"].clone() } else { json!({ "kind": "lab", "id": learner["id"] }) };
    let job = Job { p, learner, judge, targets, weights };
    run_job(b, &cfg, spec, move |x| best_work(x, job))
}

struct Job {
    p: BestPlan,
    learner: Value,
    judge: Value,
    targets: Option<Vec<Value>>,
    weights: Value,
}

/// Counts of how the answers were marked.
#[derive(Default)]
struct Marks {
    checked: Cell<u64>,
    judged: Cell<u64>,
    unreadable: Cell<u64>,
}

fn bump(c: &Cell<u64>) {
    c.set(c.get() + 1);
}

fn best_work(x: &Ctx, job: Job) -> Result<Value, String> {
    let Job { p, learner, judge, targets, weights } = job;
    let b = x.b;
    let cfg = x.cfg.clone();
    let v = &p.view;
    let t = &p.teach;
    let log_fn = page_log(&cfg, "best");
    let log: Log = &log_fn;
    let here = v["where"] == "here";
    let slug = js::string(v.get("slug"));
    let (ln, jn) = (js::string(learner.get("name")), js::string(judge.get("name")));
    let data = best_dir(&cfg).join(&slug);
    let work = lab_models_dir(&cfg).join("best").join(&slug);
    let n_answers = v["answers"].as_u64().unwrap_or(ANSWERS_DEFAULT);
    let use_key = v["key"] == true;
    let rescue = v["rescue"] == true;
    let way = js::string(v.get("way"));
    b.lab.update(&cfg, &x.id, |r| {
        r["slug"] = json!(format!("best-{slug}"));
        r["origin"] = json!(text(t.brain.get("repo").filter(|v| truthy(Some(v)))));
    });
    std::fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    x.set("questions", "running", None);
    let mut qfile = PathBuf::from(js::string_or_empty(t.lessons.get("file")));
    let repo = js::string_or_empty(t.lessons.get("repo"));
    let url = js::string_or_empty(t.lessons.get("url"));
    if !repo.is_empty() || !url.is_empty() {
        qfile = data.join("questions.jsonl");
        let (url, token) = if !url.is_empty() {
            (url, String::new())
        } else {
            let rev = js::string_or_empty(t.lessons.get("revision"));
            let file: Vec<String> = js::string(t.lessons.get("hfFile")).split('/').map(crate::lab_hf::encode_uri_component).collect();
            (format!("https://huggingface.co/datasets/{repo}/resolve/{}/{}", crate::lab_hf::encode_uri_component(if rev.is_empty() { "main" } else { &rev }), file.join("/")), crate::lab_hf::key_value(b, &cfg, "HF_TOKEN"))
        };
        teach::download(b, &url, &qfile, &token, 4e9, &x.stop, &mut |_, _| {})?;
    }
    let qs = read_questions(&qfile, v.pointer("/questions/count").and_then(Value::as_u64).unwrap_or(LIMIT_DEFAULT) as usize);
    if qs.len() < 4 {
        return Err("Fewer than 4 questions could be read from those lessons.".into());
    }
    let held = hold_back(qs.len());
    x.set("questions", "done", None);
    x.set("answers", "running", None);
    let server = tool(&cfg, &b.machine, "llama-server").path;
    let serve = |gguf: &str| start_server(&server, gguf, Serve::default(), &child_env(b), &x.stop, log);
    let total = qs.len() as f64;

    // 1. The small brain answers: several times each, and once plainly for the held-back questions.
    let mut cand: Vec<Vec<String>> = vec![vec![]; qs.len()];
    let mut before: Vec<Option<String>> = vec![None; qs.len()];
    {
        let srv = serve(&js::string(learner.get("gguf")))?;
        for (i, q) in qs.iter().enumerate() {
            if held.contains(&i) {
                before[i] = Some(sample(srv.port, &q.messages, 0.0, 0, ANSWER_TOKENS, &x.stop)?);
            } else {
                for k in 0..n_answers {
                    cand[i].push(sample(srv.port, &q.messages, TEMP, 1000 + k, ANSWER_TOKENS, &x.stop)?);
                }
            }
            x.progress(5.0 + (45.0 * (i as f64 + 1.0)) / total, Some(&format!("{ln} answers: question {} of {}", i + 1, qs.len())));
        }
    }
    x.set("answers", "done", None);
    x.set("judge", "running", None);

    // 2. The big brain judges (or the checker marks), and writes its own answer where none was good enough.
    let marks = Marks::default();
    let score = |port: u16, q: &Question, list: &[String]| -> Result<Option<Vec<f64>>, String> {
        if use_key && !q.key.is_empty() && checkable(&q.key) {
            bump(&marks.checked);
            return Ok(Some(list.iter().map(|a| check_answer(a, &q.key)).collect()));
        }
        let key = if use_key { js::slice(&q.key, 2000) } else { String::new() };
        let s = steady_scores(&mut |l| Ok(parse_scores(&sample(port, &judge_messages(q, l, &key), 0.0, 0, 120, &x.stop)?, l.len())), list)?;
        bump(if s.is_some() { &marks.judged } else { &marks.unreadable });
        Ok(s)
    };
    let (mut rows, mut best_rows, mut pair_rows): (Vec<Value>, Vec<Value>, Vec<Value>) = (vec![], vec![], vec![]);
    let (mut rescued, mut held_score, mut held_n) = (0u64, 0f64, 0u64);
    let mut scored: Vec<(usize, Vec<f64>, usize, usize)> = vec![];
    {
        let srv = serve(&js::string(judge.get("gguf")))?;
        for (i, q) in qs.iter().enumerate() {
            if held.contains(&i) {
                let a = before[i].clone().unwrap_or_default();
                let s = score(srv.port, q, std::slice::from_ref(&a))?;
                if let Some(s) = &s {
                    held_score += s[0];
                    held_n += 1;
                }
                rows.push(json!({ "i": i, "held": true, "before": a, "score": s.map(|s| js::num(s[0])).unwrap_or(Value::Null) }));
            } else {
                let Some(s) = score(srv.port, q, &cand[i])? else {
                    rows.push(json!({ "i": i, "answers": cand[i], "scores": null }));
                    continue;
                };
                let pk = pick(&s);
                let (mut best, mut from) = (cand[i][pk.best].clone(), "own");
                if !pk.good && rescue {
                    best = sample(srv.port, &q.messages, 0.0, 0, ANSWER_TOKENS, &x.stop)?;
                    from = "judge";
                    rescued += 1;
                }
                if pk.good || from == "judge" {
                    let mut m = q.messages.clone();
                    m.push(json!({ "role": "assistant", "content": best }));
                    best_rows.push(json!({ "messages": m }));
                }
                if pk.pair {
                    pair_rows.push(json!({ "messages": q.messages, "chosen": cand[i][pk.best], "rejected": cand[i][pk.worst] }));
                }
                rows.push(json!({ "i": i, "answers": cand[i], "scores": s.iter().map(|x| js::num(*x)).collect::<Vec<_>>(), "best": pk.best, "worst": pk.worst, "from": from }));
                scored.push((i, s, pk.best, pk.worst));
            }
            x.progress(50.0 + (25.0 * (i as f64 + 1.0)) / total, Some(&format!("{jn} judges: question {} of {}", i + 1, qs.len())));
        }
    }
    let with_q: Vec<Value> = rows
        .iter()
        .map(|r| {
            let mut r = r.clone();
            let i = r["i"].as_u64().unwrap_or(0) as usize;
            r["question"] = json!(qs[i].last());
            r
        })
        .collect();
    jsonl(&data.join("answers.jsonl"), &with_q)?;
    let (best_file, pairs_file) = (data.join("best.jsonl"), data.join("pairs.jsonl"));
    jsonl(&best_file, &best_rows)?;
    jsonl(&pairs_file, &pair_rows)?;
    let sn = scored.len() as f64;
    let avg_all = if scored.is_empty() { Value::Null } else { js::num(js::round((10.0 * scored.iter().map(|(_, s, _, _)| s.iter().sum::<f64>() / s.len() as f64).sum::<f64>()) / sn)) };
    let avg_best = if scored.is_empty() { Value::Null } else { js::num(js::round((10.0 * scored.iter().map(|(_, s, b, _)| s[*b]).sum::<f64>()) / sn)) };
    let examples: Vec<Value> = scored
        .iter()
        .filter(|(_, s, b, w)| s[*b] - s[*w] >= GAP)
        .take(3)
        .map(|(i, s, b, w)| json!({ "question": js::slice(&qs[*i].last(), 300), "best": js::slice(&cand[*i][*b], 600), "bestScore": js::num(s[*b]), "worst": js::slice(&cand[*i][*w], 600), "worstScore": js::num(s[*w]) }))
        .collect();
    let mut report = json!({
        "asked": qs.len(), "answers": n_answers, "judged": marks.judged.get(), "checked": marks.checked.get(), "unreadable": marks.unreadable.get(),
        "taughtBest": best_rows.len(), "pairs": pair_rows.len(), "rescued": rescued, "held": held.len(),
        "before": { "judge": if held_n > 0 { js::num(js::round((10.0 * held_score) / held_n as f64)) } else { Value::Null } },
        "average": avg_all, "bestOf": avg_best, "examples": examples, "way": way, "judgeName": jn, "targets": v["targets"],
    });
    if marks.unreadable.get() > 0 {
        log(&format!("{} judgements couldn't be read as scores", marks.unreadable.get()));
    }
    x.set("judge", "done", None);
    let (use_best, use_pairs) = (way != "pairs", way != "best");
    if use_best && best_rows.is_empty() && !(use_pairs && !pair_rows.is_empty()) {
        return Err("None of the answers scored well enough to teach, and there were no pairs. Try more answers per question, or let the judge write its own.".into());
    }
    if !use_best && pair_rows.is_empty() {
        return Err("No pair of answers was far enough apart to teach from. Try more answers per question, or Best of its own.".into());
    }

    if !here {
        x.set("plan", "running", None);
        let saved = teach::save_teach_plan(b, &json!({ "name": v["name"], "brain": weights, "lessons": { "kind": "local", "value": js::ps(&best_file) } }))?;
        x.set("plan", "done", None);
        report["forgePlan"] = saved["file"].clone();
        report["line"] = saved["line"].clone();
        return Ok(report);
    }

    x.set("teach", "running", None);
    let tr = teach::trainer_state(&cfg, &b.machine);
    let mut env = child_env(b);
    for (k, val) in [("PYTHONIOENCODING", "utf-8"), ("HF_HUB_DISABLE_TELEMETRY", "1")] {
        env.retain(|(x, _)| x != k);
        env.push((k.into(), val.into()));
    }
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    teach::write_scripts(&tr.dir)?;
    let run = Run { b, cfg: &cfg, tr: &tr, env: &env, stop: &x.stop, log };
    let base = teach::fetch_base(&run, &t.brain, &work, &|pc| x.progress(pc, None))?;
    // With parts, teach.py --direct changes just those weights and saves the whole brain; without, it teaches an
    // adapter that's folded in.
    let adapter = work.join(if targets.is_some() { "taught" } else { "adapter" });
    let tfile = data.join("targets.json");
    if let Some(list) = &targets {
        write_json(&tfile, &json!({ "targets": list })).map_err(|e| e.to_string())?;
    }
    let last_loss = Cell::new(None::<f64>);
    let (skipped, learned, mods, fell, pair_won) = (Cell::new(0u64), Cell::new(0u64), Cell::new(None::<u64>), Cell::new(0u64), Cell::new(None::<u64>));
    let mut args = vec![js::ps(&tr.dir.join("teach.py")), "--base".into(), js::ps(&base), "--out".into(), js::ps(&adapter), "--epochs".into(), "1".into()];
    if use_best && !best_rows.is_empty() {
        args.extend(["--lessons".into(), js::ps(&best_file)]);
    }
    if use_pairs && !pair_rows.is_empty() {
        args.extend(["--pairs".into(), js::ps(&pairs_file)]);
    }
    if targets.is_some() {
        args.extend(["--targets".into(), js::ps(&tfile), "--direct".into()]);
    }
    teach::tool_run(&tr.python, &args, &env, &x.stop, log, &|l| read_line(l, x, &last_loss, &skipped, &learned, &mods, &fell, &pair_won))?;
    x.set("teach", "done", None);
    x.set("fold", "running", None);
    let learner_gguf = js::string_or_empty(learner.get("gguf"));
    let (before_file, after) = if targets.is_some() {
        let after = work.join(format!("{slug}-Q4_K_M.gguf"));
        teach::fold_full(&run, &adapter, &[(after.clone(), "Q4_K_M".into())], &work, "taught")?;
        let _ = std::fs::remove_dir_all(&adapter);
        if !js::string_or_empty(t.brain.get("repo")).is_empty() && base.starts_with(&work) {
            let _ = std::fs::remove_dir_all(work.join("base"));
        }
        (PathBuf::from(&learner_gguf), after)
    } else {
        teach::fold_adapter(&run, t, &work, &base, &adapter, &|pc| x.progress(pc, None))?
    };
    x.set("fold", "done", None);
    x.set("after", "running", None);

    // 3. After: the new brain answers the held-back questions plainly, the judge scores them; then the Quick quiz.
    let mut after_ans: Vec<(usize, String)> = vec![];
    {
        let srv = serve(&js::ps(&after))?;
        for i in &held {
            after_ans.push((*i, sample(srv.port, &qs[*i].messages, 0.0, 0, ANSWER_TOKENS, &x.stop)?));
        }
    }
    let (mut a_score, mut a_n) = (0f64, 0u64);
    {
        let srv = serve(&js::string(judge.get("gguf")))?;
        for (i, a) in &after_ans {
            if let Some(s) = score(srv.port, &qs[*i], std::slice::from_ref(a))? {
                a_score += s[0];
                a_n += 1;
            }
        }
    }
    let was_file = if learner_gguf.is_empty() { js::ps(&before_file) } else { learner_gguf.clone() };
    let was = match teach::quiz_file(b, &cfg, &was_file, &x.stop) {
        Ok(w) => Some(w),
        Err(e) if x.stopped() => return Err(e),
        Err(e) => {
            log(&format!("before quiz: {e}"));
            None
        }
    };
    let now = teach::quiz_file(b, &cfg, &js::ps(&after), &x.stop)?;
    x.set("after", "done", None);
    let size = std::fs::metadata(&after).map(|m| js::round((m.len() as f64 / 1e9) * 10.0) / 10.0).unwrap_or(0.0);
    let after_s = b.machine.path_text(&after);
    b.lab.update(&cfg, &x.id, |r| {
        r["files"] = json!({ "gguf": after_s });
        r["sizeGB"] = js::num(size);
    });
    let mut out = report.as_object().cloned().unwrap_or_default();
    out.insert("after".into(), json!({ "judge": if a_n > 0 { js::num(js::round((10.0 * a_score) / a_n as f64)) } else { Value::Null } }));
    out.insert("made".into(), json!({ "score": now["score"], "tps": now["tps"] }));
    out.insert("from".into(), was.map(|w| json!({ "score": w["score"] })).unwrap_or(Value::Null));
    out.insert("sizeGB".into(), js::num(size));
    out.insert("madeHere".into(), json!(true));
    out.insert("lessons".into(), json!([format!("best answers judged by {jn}")]));
    out.insert("learned".into(), json!(learned.get()));
    out.insert("skipped".into(), json!(skipped.get()));
    out.insert("loss".into(), last_loss.get().map(js::num).unwrap_or(Value::Null));
    if targets.is_some() {
        out.insert("parts".into(), json!({ "modules": mods.get(), "fellBack": fell.get() }));
    }
    if let Some(w) = pair_won.get() {
        out.insert("pairsLeaned".into(), json!(w));
    }
    let mut out = Value::Object(out);
    out["saw"] = json!(best_saw(&out, &jn));
    let mut rec = Map::new();
    rec.insert("name".into(), v["name"].clone());
    rec.insert("from".into(), json!(ln));
    rec.insert("judge".into(), json!(jn));
    rec.insert("way".into(), json!(way));
    for (k, val) in out.as_object().unwrap() {
        if k != "examples" {
            rec.insert(k.clone(), val.clone());
        }
    }
    rec.insert("at".into(), js::num(crate::lab_play::now()));
    write_json(&data.join("best.json"), &Value::Object(rec)).map_err(|e| e.to_string())?;
    Ok(out)
}

/// teach.py's lines: "progress d n", "loss x", "skipped n", "targets m f", "pairs n won", "done n".
#[allow(clippy::too_many_arguments)]
fn read_line(l: &str, x: &Ctx, loss: &Cell<Option<f64>>, skipped: &Cell<u64>, learned: &Cell<u64>, mods: &Cell<Option<u64>>, fell: &Cell<u64>, pair_won: &Cell<Option<u64>>) {
    let two = |src: &str| jsre::first(src, "", l).map(|m| (m[1].as_ref().map(|x| x.1.clone()).unwrap_or_default(), m.get(2).cloned().flatten().map(|x| x.1).unwrap_or_default()));
    let n = |s: &str| s.parse::<f64>().unwrap_or(f64::NAN);
    if let Some((d, t)) = two(r"^progress (\d+) (\d+)") {
        let ls = loss.get().map(|v| format!(", loss {}", nt(v))).unwrap_or_default();
        x.progress(75.0 + (12.0 * n(&d)) / n(&t), Some(&format!("Teach: {d} of {t}{ls}")));
    } else if let Some((v, _)) = two(r"^loss ([\d.]+)") {
        loss.set(Some(js::str_number(&v)));
    } else if let Some((v, _)) = two(r"^skipped (\d+)") {
        skipped.set(n(&v) as u64);
    } else if let Some((m, f)) = two(r"^targets (\d+) (\d+)") {
        mods.set(Some(n(&m) as u64));
        fell.set(n(&f) as u64);
    } else if let Some((_, w)) = two(r"^pairs (\d+) (\d+)") {
        pair_won.set(Some(n(&w) as u64));
    } else if let Some((v, _)) = two(r"^done (\d+)") {
        learned.set(n(&v) as u64);
    }
}

/// bestSaw: one line on what happened, in words.
pub fn best_saw(t: &Value, judge: &str) -> String {
    let mut bits = vec![];
    if let (Some(a), Some(c)) = (t.pointer("/before/judge").and_then(Value::as_f64), t.pointer("/after/judge").and_then(Value::as_f64)) {
        bits.push(format!("On the {} held-back questions, {judge} scored it {} out of 100 before and {} after.", js::string(t.get("held")), nt(a), nt(c)));
    }
    if let (Some(a), Some(c)) = (t.get("average").and_then(Value::as_f64), t.get("bestOf").and_then(Value::as_f64)) {
        bits.push(format!("Its answers averaged {}; picking the best of {} each time averaged {}, and that gap is what it was taught.", nt(a), js::string(t.get("answers")), nt(c)));
    }
    if let Some(p) = t.get("parts").filter(|p| p.is_object()) {
        let fell = js::number(p.get("fellBack"));
        let more = if fell != 0.0 && fell.is_finite() { format!(" ({} picked parts couldn't be changed on their own, so the block around each one learned instead)", nt(fell)) } else { String::new() };
        bits.push(format!("Only {} parts of the brain changed{more}.", js::string(p.get("modules"))));
    }
    bits.join(" ")
}

/// useBest: the Lab's own Use in Bob, then the card says it was made here and how.
pub fn use_best(b: &Brain, c: &Call, run_id: &str) -> Reply {
    let cfg = b.cfg();
    let Some(r) = b.lab.runs(&cfg).into_iter().find(|x| x["id"] == json!(run_id) && x["kind"] == json!("best")) else {
        return Reply::err(400, "That isn't a brain from the Best answers page.");
    };
    let call = Call { body: Some(json!({ "run": run_id })), ..c.clone() };
    let out = crate::lab_jobs::use_run(b, &call);
    if out.status != 200 {
        return out;
    }
    let file = lab_dir(&cfg).join("made.json");
    let mut list = js::read_json_strict(&file).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let mid = format!("lab-{}", text(r.get("slug")));
    if let Some(e) = list.iter_mut().find(|m| m["id"] == json!(mid)) {
        e["madeHere"] = json!(true);
        e["origin"] = json!(text(r.get("origin").filter(|v| truthy(Some(v)))));
        e["lessons"] = r.pointer("/report/lessons").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!([]));
        let judge = r.pointer("/report/judgeName").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "a bigger brain".into());
        let what = text(e.get("what").filter(|v| truthy(Some(v))));
        e["what"] = json!(js::trim(&format!("Taught here from {}'s own best answers, judged by {judge}. {what}", text(r.get("fromName")))));
        if write_json(&file, &Value::Array(list)).is_err() {
            return Reply::err(500, "made.json couldn't be written.");
        }
    }
    out
}

/// bestParts: what fNRI has for one brain: its scans (with their skills) and the parts lists saved from the viewer.
pub fn best_parts(b: &Brain, id: Option<&Value>) -> Value {
    let cfg = b.cfg();
    let Some(brain) = brain_of(b, &cfg, id) else { return json!({ "recordings": [], "lists": [] }) };
    let recs: Vec<Value> = crate::lab_watch::list_recordings(&cfg, &brain)
        .into_iter()
        .take(12)
        .map(|r| {
            let skills = crate::lab_watch::read_recording(b, &json!({ "brain": brain["id"], "id": r["id"] })).map(|x| x["skills"].clone()).unwrap_or(json!([]));
            json!({ "id": r["id"], "name": r["name"], "when": r["when"], "skills": skills })
        })
        .collect();
    json!({ "recordings": recs, "lists": list_target_files(&cfg, &brain) })
}

/// POST /api/lab/best/* (lab-best.js bestRoute; GET /api/lab/best is lab_view.rs get_best).
pub fn best_route(b: &Brain, c: &Call) -> Reply {
    if !crate::lab::lab_on(&b.cfg()) {
        return Reply::err(403, "The Lab is off.");
    }
    let bd = body(c);
    if c.path == "/api/lab/best/parts" {
        let id = json!(text(get(&bd, "brain").filter(|v| truthy(Some(v)))));
        return Reply::ok(best_parts(b, Some(&id)));
    }
    if !c.local {
        return Reply::err(403, "This can only be started on this replicant matrix itself for now.");
    }
    match c.path.as_str() {
        "/api/lab/best/plan" => {
            let p = plan_best(b, &bd);
            let mut view = p.view.as_object().cloned().unwrap_or_default();
            let w = view.remove("weights").unwrap_or(Value::Null);
            view.insert("weights".into(), json!({ "name": w.get("name"), "paramsB": w.get("paramsB"), "repo": w.get("repo") }));
            Reply::ok(Value::Object(view))
        }
        "/api/lab/best/start" => reply(start_best(b, &bd, get(&bd, "unload") == Some(&json!(true)))),
        "/api/lab/best/use" => use_best(b, c, &text(get(&bd, "id").filter(|v| truthy(Some(v))))),
        _ => Reply::err(404, "no"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checker_reads_final_values() {
        assert!(checkable("42"));
        assert!(checkable("Paris"));
        assert!(!checkable("It doubles each time because the growth is exponential and so on for many steps here"));
        assert_eq!(check_answer("So, it arrives at **4:15**.", "**Answer: 4:15**"), 10.0);
        assert_eq!(check_answer("$$\\boxed{30}$$", "**30**"), 10.0);
        assert_eq!(check_answer("The answer is 31.", "30"), 0.0);
        assert_eq!(check_answer("**Final answer:**\n**2, 4, 7, 9**", "2, 4, 7, 9"), 10.0);
        assert_eq!(check_answer("It is 1,000 in all.", "1000"), 10.0);
        assert_eq!(check_answer("I think it's paris, France.", "Paris"), 10.0);
        assert_eq!(check_answer("Comparison", "Paris"), 0.0);
        assert_eq!(check_answer("It takes 150 minutes.", "It takes 150 minutes."), 10.0);
    }

    #[test]
    fn scores_picks_and_held_back_questions() {
        assert_eq!(parse_scores("<think>1 2 3</think>{\"scores\": [9, 12, -1]}", 3), Some(vec![9.0, 10.0, 0.0]));
        assert_eq!(parse_scores("First 7, then 3.", 2), Some(vec![7.0, 3.0]));
        assert_eq!(parse_scores("no", 1), None);
        let mut asked = vec![];
        let s = steady_scores(
            &mut |l| {
                asked.push(l.to_vec());
                Ok(Some(if l[0] == "a" { vec![8.0, 2.0] } else { vec![3.0, 9.0] }))
            },
            &["a".into(), " A ".into(), "b".into()],
        )
        .unwrap();
        assert_eq!(s, Some(vec![8.5, 8.5, 2.5]));
        assert_eq!(asked, vec![vec!["a".to_string(), "b".into()], vec!["b".to_string(), "a".into()]]);
        let p = pick(&[3.0, 9.0, 6.0]);
        assert_eq!((p.best, p.worst, p.good, p.pair), (1, 0, true, true));
        assert!(!pick(&[5.0, 5.0]).pair);
        assert_eq!(hold_back(9), Vec::<usize>::new());
        assert_eq!(hold_back(20), vec![2, 6, 10, 14, 18]);
        assert_eq!(hold_back(1000).len(), 40);
        let e = clean_targets(&json!([{ "kind": "expert", "layer": 0, "index": 4 }]), 2.0, 4.0).unwrap_err();
        assert_eq!(e, "This brain has experts 0 to 3.");
        assert_eq!(clean_targets(&json!([{ "kind": "attn", "layer": 1 }, { "kind": "attn", "layer": 1, "index": 3 }]), 2.0, 4.0).unwrap(), vec![json!({ "kind": "attn", "layer": 1, "index": 0 })]);
    }
}
