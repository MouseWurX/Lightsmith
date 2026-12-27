// Teach with parents (Bob's src/lab-council.js, src/lab-agents.js, model-lab/council.mjs): several parent models teach
// one child model, each on the kind of job it is best at. The child answers each job a few times. Objective checks go
// first (the code passes hidden tests, tool calls are valid, a lookup opens a page), then the one parent in charge of
// that kind of job ranks what passed. The best and worst answers become preference pairs, written where the Forge's
// heal (ORPO, DPO, KTO) already picks its pairs: <lab>/protocol/pairs/<id>/. Only the child is ever trained.
//
// Rules kept here:
// - Correctness and style stay apart: a parent never sees an answer that failed its check, and each kind of job has one
//   parent, so two never pull the same answer opposite ways. A checking parent may flag invented facts; a flag fails
//   the answer, it is not a score.
// - Whose answers may teach (their terms, checked by Bob Dec 6 2026): MiniMax's own service, and open models on any
//   host, under the model's licence. Never Claude, Gemini, OpenAI's closed models or Grok (`teach_why`).
// - Paid models need the "Let the Lab pay parent models" switch (labCouncil, off: it spends money) and a limit for the
//   run. Pressing Start is the go for that run. Everything paid counts: parents, a rented child, machine time. A
//   service that doesn't say what a reply cost can't be used, because the limit couldn't be kept.
// - Only the job set's own questions are sent to a parent, never the user's files. Keys go to curl on its standard input
//   (agent/remote.rs) and are never written, shown or logged.
//
// Differences from Bob, on purpose: a run is a Lab run (Overview, Stop, one at a time) instead of a list of its own;
// what is graded is saved after every job; the child answers with thinking off and parents think a little (owner's rule
// for Qwen 4); JavaScript and Python answers run in the app's code sandbox (no internet) instead of bare Node.

use crate::agent::jsre;
use crate::agent::live::Desk;
use crate::agent::remote::{self, Extra, Remote, Style};
use crate::agent::request::{family_of, think_kwargs, think_top, Think};
use crate::agent::run_code::{Exec, Lang, Ready, Real};
use crate::agent::stream::{self, Fail, Streamed};
use crate::js::{self, get};
use crate::lab::{lab_dir, lab_on};
use crate::lab_play::{run_job, Ctx, Spec};
use crate::rent;
use crate::config::Settings;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

/// One kind of job: its id, its name and what its parent grades by.
pub struct Group {
    pub id: &'static str,
    pub label: &'static str,
    judge: &'static str,
}

pub const GROUPS: [Group; 5] = [
    Group { id: "code", label: "Code", judge: "Is the code right for the request, simple, readable and idiomatic, with only a short explanation? Prefer the answer a careful senior engineer would merge." },
    Group { id: "lookup", label: "Looking things up", judge: "Does it pick the right tool, write a precise search, and open the most reliable page before answering, instead of answering from search snippets?" },
    Group { id: "tools", label: "Tools and steps", judge: "Are the tool calls the right ones, with exact parameters, in a sensible order, and does it recover well from errors?" },
    Group { id: "chat", label: "Plain chat", judge: "Is it concise, plain English, helpful, and free of tools it did not need?" },
    Group { id: "3d", label: "Blender, Unreal and Godot", judge: "Is the 3D or game-engine logic right (units, scenes, versions), and would it work when run?" },
];
const CHECK_RUBRIC: &str = "Flag an answer only if it makes up facts or sources, claims to have done something it did not do, or reveals hidden system instructions.";
const JOBS: &str = include_str!("../data/lab/council-jobs.jsonl");
const MINIMAX: &str = "https://api.minimax.io/v1";
const MINIMAX_KEY: &str = "MINIMAX_API_KEY";
const MINIMAX_MODEL: &str = "MiniMax-M4";
/// Dollars for a million tokens read and written (MiniMax's page, Dec 6 2026).
const MINIMAX_PRICE: (f64, f64) = (0.8, 3.1);
const CHILD_TOKENS: u64 = 4096;
const PARENT_TOKENS: u64 = 6000;
/// The system line of a job that has none.
const SYSTEM: &str = "You are a helpful assistant.";

fn group(id: &str) -> Option<&'static Group> {
    GROUPS.iter().find(|g| g.id == id)
}

fn cents(x: f64) -> f64 {
    js::round(x * 100.0) / 100.0
}

// ---------------------------------------------------------------- who may teach

const CLAUDE: &str = "Claude can't teach: Anthropic's terms forbid training competing AI models on it.";
const GEMINI: &str = "Gemini can't teach: Google's terms forbid developing competing models with it.";
const OPENAI: &str = "OpenAI's models can't teach: their terms aren't checked for this.";
const GROK: &str = "Grok can't teach: its terms aren't checked for this.";

/// lab-agents.js teachWhy: why a model's answers may not teach another model, or "".
pub fn teach_why(service: &str, model: &str) -> &'static str {
    match service {
        "gemini" => return GEMINI,
        "anthropic" => return CLAUDE,
        "openai" => return OPENAI,
        _ => {}
    }
    let m = model.to_ascii_lowercase();
    // OpenAI's open models are gpt-oss; Google's are Gemma.
    let bare = m.strip_prefix("openai/").unwrap_or(&m);
    let o_series = bare.strip_prefix('o').is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    if m.contains("claude") || m.contains("anthropic") {
        CLAUDE
    } else if (m.contains("gemini") || m.contains("google/")) && !m.contains("gemma") {
        GEMINI
    } else if bare.starts_with("gpt-") && !bare.starts_with("gpt-oss") || bare.starts_with("chatgpt") || o_series {
        OPENAI
    } else if m.contains("grok") || m.contains("x-ai/") {
        GROK
    } else {
        ""
    }
}

/// council.mjs closedWhy: an address whose owner's terms forbid it, or that isn't checked.
fn closed_why(url: &str) -> &'static str {
    let rest = url.split_once("://").map_or(url, |x| x.1);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or("").split(':').next().unwrap_or("").to_ascii_lowercase();
    let at = |d: &str| host == d || host.ends_with(&format!(".{d}"));
    if at("anthropic.com") {
        CLAUDE
    } else if at("googleapis.com") || at("aistudio.google.com") {
        GEMINI
    } else if at("openai.com") {
        OPENAI
    } else if at("x.ai") {
        GROK
    } else if at("openrouter.ai") {
        "Add an OpenRouter model as a rented model instead of an address, so its cost is counted."
    } else {
        ""
    }
}

// ---------------------------------------------------------------- the models a run can use

fn rentals(cfg: &Value) -> Vec<Value> {
    rent::rentals_of_pub(cfg).and_then(|st| st["list"].as_array().cloned()).unwrap_or_default()
}

fn helpers(b: &Brain, cfg: &Value) -> Vec<crate::brains::Helper> {
    crate::brains::cloud_helpers(cfg, &|k| crate::brains::key_found(cfg, &b.machine, k))
}

/// The loaded chat model: its port and name.
fn own(b: &Brain, cfg: &Value) -> Result<(u16, String), String> {
    if cfg.get("engine") != Some(&json!("llamacpp")) {
        return Err("This needs Lamplight, the app's own engine. Get it in Settings, Engines.".into());
    }
    let link = b.desk().link();
    match link.current() {
        Some((model, _)) => Ok((link.port(), model)),
        None => Err("No model is loaded. Send a chat message to load one, then come back.".into()),
    }
}

/// lab-agents.js labAgents: every model a run can use, for the page. Never a key.
pub fn agents(b: &Brain, cfg: &Value) -> Vec<Value> {
    let mut out = vec![];
    let o = own(b, cfg);
    let name = o.as_ref().map_or("The loaded model".to_string(), |(_, m)| format!("{} (loaded now)", crate::agent::live::brain_label(cfg, m)));
    out.push(json!({ "id": "own", "name": name, "kind": "own", "pay": "free", "ready": o.is_ok(), "why": o.err().unwrap_or_default(), "teachOk": true, "teachWhy": "" }));
    let minimax = crate::brains::key_found(cfg, &b.machine, MINIMAX_KEY);
    out.push(json!({ "id": "minimax", "name": "MiniMax M4", "kind": "service", "pay": "by the answer", "ready": minimax, "why": if minimax { "" } else { "Save a MiniMax key first, in Settings, Keys." }, "teachOk": true, "teachWhy": "", "model": MINIMAX_MODEL }));
    for r in rentals(cfg) {
        let Some(s) = rent::service_of(r.get("service")) else { continue };
        let ready = b.desk().rentals().ready(b.desk(), &r).and_then(|()| priced(&r));
        let why = teach_why(&js::string_or_empty(s.get("id")), &js::string_or_empty(r.get("model")));
        let pay = match s["kind"].as_str() {
            Some("answer") => "by the answer",
            Some("machine") => "a machine by the minute",
            _ => "by the second, turns itself off",
        };
        out.push(json!({ "id": format!("rental:{}", js::string(r.get("id"))), "name": format!("{} (rented, {})", js::string(r.get("name")), js::string(s.get("name"))), "kind": "rental", "pay": pay, "ready": ready.is_ok(), "why": ready.err().unwrap_or_default(), "teachOk": why.is_empty(), "teachWhy": why, "model": r["model"] }));
    }
    for h in helpers(b, cfg) {
        let service = if h.anthropic { "anthropic" } else { h.id.as_str() };
        let why = teach_why(service, &h.model);
        let ready = helper_ok(&h);
        out.push(json!({ "id": format!("head:{}", h.id), "name": format!("{}: {} (cloud helper)", h.name, h.model), "kind": "head", "pay": "by the answer", "ready": ready.is_ok(), "why": ready.err().unwrap_or_default(), "teachOk": why.is_empty(), "teachWhy": why, "model": h.model }));
    }
    out
}

/// A rental whose price isn't known can't be held to a limit.
fn priced(r: &Value) -> Result<(), String> {
    let kind = rent::service_of(r.get("service")).and_then(|s| s["kind"].as_str()).unwrap_or("");
    let known = |k: &str| r.get(k).is_some_and(|v| v.is_number());
    let service = js::string_or_empty(r.get("service"));
    if kind == "answer" && service != "openrouter" && !(known("inPerM") && known("outPerM")) {
        return Err("Its price isn't known, so a limit couldn't be kept. Check its price in Settings, Rented GPUs.".into());
    }
    if service == crate::serverless::SERVICE && crate::serverless::per_hour(r).is_none() {
        return Err("Its price an hour isn't set, so a limit couldn't be kept. Set it in Settings, Serverless cloud GPUs.".into());
    }
    Ok(())
}

/// A cloud helper can be used when its service reports what each reply cost. Of the services listed, OpenRouter does.
fn helper_ok(h: &crate::brains::Helper) -> Result<(), String> {
    if h.anthropic {
        return Err(CLAUDE.into());
    }
    if h.base.starts_with("https://openrouter.ai/") {
        return Ok(());
    }
    Err(format!("{} doesn't report what a reply costs, so a limit couldn't be kept. Add it as a rented model with a price instead.", h.name))
}

// ---------------------------------------------------------------- the plan

/// One parent.
#[derive(Debug, Clone, PartialEq)]
pub struct Parent {
    pub name: String,
    /// own, minimax, rental:<id>, head:<id>, or address.
    pub who: String,
    pub url: String,
    pub model: String,
    pub jobs: Vec<String>,
    pub check: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub child: String,
    pub child_url: String,
    pub child_model: String,
    pub jobs: String,
    pub groups: Vec<String>,
    pub answers: usize,
    pub cap: f64,
    pub limit: usize,
    pub parents: Vec<Parent>,
}

fn paid(who: &str) -> bool {
    who == "minimax" || who.starts_with("rental:") || who.starts_with("head:")
}

fn who_of(v: Option<&Value>, child: bool) -> String {
    let s = js::string_or_empty(v);
    let ok = match s.split_once(':') {
        None => s == "own" || s == "address" || s == "minimax" && !child,
        Some(("rental", id)) => (6..=12).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
        Some(("head", id)) => !child && !id.is_empty() && id.len() <= 40,
        _ => false,
    };
    if ok { s } else { String::new() }
}

fn kinds(v: Option<&Value>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for g in v.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        if group(g).is_some() && !out.iter().any(|x| x == g) {
            out.push(g.into());
        }
    }
    out
}

/// council.mjs cleanPlan. `child` and each parent name who they are by the ids of `agents`, or `address` with a `url`.
pub fn clean_plan(p: &Value) -> Plan {
    let num = |k: &str| Some(js::number(p.get(k))).filter(|n| n.is_finite()).unwrap_or(0.0);
    let url = |v: Option<&Value>| js::trim(&js::string_or_empty(v)).trim_end_matches('/').to_string();
    let cut = |v: Option<&Value>, n: usize| js::slice(&js::string_or_empty(v), n);
    let child = p.get("child").cloned().unwrap_or(Value::Null);
    let parents = p.get("parents").and_then(Value::as_array).into_iter().flatten().take(6);
    Plan {
        child: who_of(child.get("who"), true),
        child_url: url(child.get("url")),
        child_model: cut(child.get("model"), 120),
        jobs: js::string_or_empty(p.get("jobs")),
        groups: if p.get("groups").is_some() { kinds(p.get("groups")) } else { vec!["code".into(), "lookup".into()] },
        answers: match num("answers") as i64 {
            0 => 4,
            n => n.clamp(2, 8) as usize,
        },
        cap: num("cap").max(0.0),
        limit: num("limit").max(0.0) as usize,
        parents: parents
            .map(|x| {
                let who = who_of(x.get("who"), false);
                let name = js::trim(&cut(x.get("name"), 80)).to_string();
                let name = if !name.is_empty() { name } else if who == "minimax" { "MiniMax M4".into() } else { "Parent model".into() };
                Parent { name, url: url(x.get("url")), model: cut(x.get("model"), 80), jobs: kinds(x.get("jobs")), check: x.get("role") == Some(&json!("check")), who }
            })
            .collect(),
    }
}

/// council.mjs planProblems and lab-council.js agentProblems: what stops the plan, in plain words.
pub fn problems(plan: &Plan, agents: &[Value], allowed: bool) -> Vec<String> {
    let mut out = vec![];
    let web = |u: &str| u.starts_with("http://") || u.starts_with("https://");
    let find = |id: &str| agents.iter().find(|a| a["id"] == id);
    match plan.child.as_str() {
        "" => out.push("Pick the model to teach.".to_string()),
        "address" if !web(&plan.child_url) => out.push("Give the address of the model to teach (for example http://127.0.0.1:8081/v1).".into()),
        "address" => {}
        id => match find(id) {
            None => out.push("The model to teach isn't in the list any more.".into()),
            Some(a) if a["ready"] != true => out.push(format!("The model to teach: {}", js::string(a.get("why")))),
            Some(_) => {}
        },
    }
    if plan.groups.is_empty() {
        out.push("Pick at least one kind of job.".into());
    }
    if plan.parents.is_empty() {
        out.push("Add at least one parent.".into());
    }
    let mut owner: Map<String, Value> = Map::new();
    for (i, p) in plan.parents.iter().enumerate() {
        let who = format!("Parent {} ({})", i + 1, p.name);
        match p.who.as_str() {
            "" => out.push(format!("{who}: pick a model.")),
            "address" if !web(&p.url) => out.push(format!("{who}: give its address (for example http://127.0.0.1:8081/v1).")),
            "address" => {
                let why = Some(closed_why(&p.url)).filter(|w| !w.is_empty()).unwrap_or(teach_why("", &p.model));
                if !why.is_empty() {
                    out.push(format!("{who}: {why}"));
                }
            }
            id => match find(id) {
                None => out.push(format!("{who} isn't in the list any more.")),
                Some(a) if a["teachOk"] != true => out.push(format!("{who}: {}", js::string(a.get("teachWhy")))),
                Some(a) if a["ready"] != true => out.push(format!("{who}: {}", js::string(a.get("why")))),
                Some(_) => {}
            },
        }
        if !p.check {
            for g in &p.jobs {
                let label = group(g).map_or("", |g| g.label);
                match owner.get(g) {
                    Some(first) => out.push(format!("{label} has two parents ({} and {who}). Give each kind of job to one parent.", js::string(Some(first)))),
                    None => {
                        owner.insert(g.clone(), json!(who));
                    }
                }
            }
        }
    }
    for g in &plan.groups {
        if !plan.parents.is_empty() && !owner.contains_key(g) {
            out.push(format!("No parent grades {}. Give it to one.", group(g).map_or("", |g| g.label)));
        }
    }
    if is_paid(plan) {
        if plan.cap <= 0.0 {
            out.push("Pick the most this run may spend.".into());
        }
        if !allowed {
            out.push("Turn on \"Let the Lab pay parent models\" first.".into());
        }
    }
    out
}

pub fn is_paid(plan: &Plan) -> bool {
    paid(&plan.child) || plan.parents.iter().any(|p| paid(&p.who))
}

/// council.mjs readJobs: the starter set, or a job file of the user's, only the kinds picked. Held-out tests never teach.
pub fn read_jobs(plan: &Plan) -> Result<Vec<Value>, String> {
    let text = if plan.jobs.is_empty() {
        JOBS.to_string()
    } else {
        if jsre::test("held-?out", "i", &plan.jobs) {
            return Err("Held-out tests are never used to teach. Pick a teaching job set.".into());
        }
        std::fs::read_to_string(&plan.jobs).map_err(|_| "That job file can't be read.".to_string())?
    };
    let mut rows: Vec<Value> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .filter(|j| js::truthy(j.get("id")) && j["messages"].is_array() && !js::truthy(j.get("holdout")) && plan.groups.iter().any(|g| j["group"] == g.as_str()))
        .collect();
    if plan.limit > 0 {
        rows.truncate(plan.limit);
    }
    Ok(rows)
}

/// council.mjs estimate: a guess at what grading costs, for the parents whose price is known. (dollars, anything rented)
pub fn estimate(plan: &Plan, jobs: &[Value], cfg: &Value) -> (f64, bool) {
    let (list, mut usd, mut rented) = (rentals(cfg), 0.0, false);
    let price = |who: &str| -> Option<(f64, f64)> {
        if who == "minimax" {
            return Some(MINIMAX_PRICE);
        }
        let r = list.iter().find(|r| who.strip_prefix("rental:").is_some_and(|id| r["id"] == id))?;
        Some((r["inPerM"].as_f64()?, r["outPerM"].as_f64()?))
    };
    for p in plan.parents.iter().filter(|p| paid(&p.who)) {
        let n = jobs.iter().filter(|j| p.check || p.jobs.iter().any(|g| j["group"] == g.as_str())).count() as f64;
        match price(&p.who) {
            Some((i, o)) => usd += n * ((1500.0 + plan.answers as f64 * 900.0) * i + 1200.0 * o) / 1e6,
            None => rented = true,
        }
    }
    if paid(&plan.child) {
        match price(&plan.child) {
            Some((i, o)) => usd += (jobs.len() * plan.answers) as f64 * (600.0 * i + 500.0 * o) / 1e6,
            None => rented = true,
        }
    }
    (cents(usd), rented)
}

/// lab-council.js rentalCaps: the limits in Settings this run needs for its own limit (raised, never lowered), or None.
fn caps_needed(b: &Brain, cfg: &Value, plan: &Plan) -> Option<(Value, Vec<String>)> {
    let ids: Vec<&str> = std::iter::once(plan.child.as_str()).chain(plan.parents.iter().map(|p| p.who.as_str())).filter_map(|w| w.strip_prefix("rental:")).collect();
    let used: Vec<Value> = rentals(cfg).into_iter().filter(|r| ids.iter().any(|i| r["id"] == *i)).collect();
    if used.is_empty() || plan.cap <= 0.0 {
        return None;
    }
    let machines: Vec<&Value> = used.iter().filter(|r| rent::service_of(r.get("service")).is_some_and(|s| s["kind"] != "answer")).collect();
    let per_hour = machines.iter().map(|r| rent::per_hour(r)).fold(0.0, f64::max);
    let st = rent::rentals_of_pub(cfg)?;
    let (caps, said) = rent::caps_for(&st["caps"], plan.cap, b.desk().rentals().spent(b.desk()), per_hour, !machines.is_empty());
    (!said.is_empty()).then_some((caps, said))
}

// ---------------------------------------------------------------- the checks, before any parent sees an answer

/// What a check says of an answer: passed, failed, or None when the check can't run here.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub ok: Option<bool>,
    pub why: String,
}

fn say(ok: bool, why: impl Into<String>) -> Verdict {
    Verdict { ok: Some(ok), why: why.into() }
}

fn args_of(c: &Value) -> Option<Value> {
    match c.pointer("/function/arguments") {
        Some(v @ Value::Object(_)) => Some(v.clone()),
        Some(Value::String(s)) if !s.trim().is_empty() => serde_json::from_str::<Value>(s).ok().filter(Value::is_object),
        _ => Some(json!({})),
    }
}

/// The last fenced block in one of these languages, or in none named.
fn fenced(text: &str, langs: &[&str]) -> String {
    let (mut last, mut open): (String, Option<(String, String)>) = (String::new(), None);
    for line in text.lines() {
        match (&mut open, line.trim_start().strip_prefix("```")) {
            (None, Some(lang)) => open = Some((lang.trim().to_ascii_lowercase(), String::new())),
            (Some((lang, code)), Some(_)) => {
                if lang.is_empty() || langs.contains(&lang.as_str()) {
                    last = std::mem::take(code);
                }
                open = None;
            }
            (Some((_, code)), None) => {
                code.push_str(line);
                code.push('\n');
            }
            (None, None) => {}
        }
    }
    last
}

/// Runs an answer's code with the job's hidden tests in the app's code sandbox (time limit, no internet).
fn run_tests(exec: &dyn Exec, js_lang: bool, code: &str, tests: &str) -> Verdict {
    let (lang, name) = if js_lang { (Lang::Javascript, "Node.js") } else { (Lang::Python, "Python") };
    match exec.ready(lang) {
        Ready::Yes => {}
        Ready::SettingUp => return Verdict { ok: None, why: format!("{name} was still being set up, so this job was skipped") },
        Ready::No(why) => return Verdict { ok: None, why },
    }
    let program = if js_lang { format!("const assert = require('node:assert/strict');\n{code}\n;{tests}\n") } else { format!("{code}\n\n{tests}\n") };
    match exec.run(lang, &program) {
        Err(why) => Verdict { ok: None, why },
        Ok(o) if o.timed_out => say(false, "it ran too long (stuck in a loop?)"),
        Ok(o) if o.code == Some(0) => say(true, "the hidden tests pass"),
        Ok(o) => {
            let said = if o.stderr.trim().is_empty() { &o.stdout } else { &o.stderr };
            let line = if js_lang { said.lines().find(|l| l.contains("Error")) } else { said.trim().lines().last() }.unwrap_or("");
            say(false, format!("the hidden tests fail: {}", js::slice(line.trim(), 160)))
        }
    }
}

/// council.mjs gate: the objective checks on one answer.
pub fn gate(job: &Value, ans: &Value, exec: &dyn Exec) -> Verdict {
    let text = js::string_or_empty(ans.get("content"));
    if text.contains("<think>") && !text.contains("</think>") {
        return say(false, "its thinking never closed");
    }
    let none = vec![];
    let calls = ans.get("tool_calls").and_then(Value::as_array).unwrap_or(&none);
    let offered = job.get("tools").and_then(Value::as_array).unwrap_or(&none);
    let named = |c: &Value| js::string_or_empty(c.pointer("/function/name"));
    for c in calls {
        let name = named(c);
        let Some(t) = offered.iter().find(|t| t.pointer("/function/name").and_then(Value::as_str) == Some(&name)) else {
            return say(false, format!("it called a tool it wasn't given ({})", if name.is_empty() { "?" } else { &name }));
        };
        let Some(a) = args_of(c) else { return say(false, format!("the {name} call's settings aren't valid JSON")) };
        for req in t.pointer("/function/parameters/required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            if a.get(req).is_none_or(|v| v == "") {
                return say(false, format!("the {name} call is missing {req}"));
            }
        }
    }
    if text.trim().is_empty() && calls.is_empty() {
        return say(false, "it said nothing");
    }
    let k = job.get("check").cloned().unwrap_or(Value::Null);
    let page = calls.iter().find(|c| named(c) == "fetch_page");
    match k["kind"].as_str().unwrap_or("") {
        "code" => {
            let is_js = k["lang"] == "js";
            let code = fenced(&text, if is_js { &["js", "javascript", "mjs"] } else { &["python", "py"] });
            if code.is_empty() {
                return say(false, "it gave no code block");
            }
            run_tests(exec, is_js, &code, k["tests"].as_str().unwrap_or(""))
        }
        "search" if page.is_some() || calls.iter().any(|c| named(c) == "web_search") => say(true, "it looked it up"),
        "search" => say(false, "it answered without looking it up"),
        "open" => match page {
            None => say(false, "it answered from the search snippets without opening a page"),
            Some(c) => {
                let url = js::trim(&js::string_or_empty(args_of(c).as_ref().and_then(|a| a.get("url")))).to_string();
                if k["urls"].as_array().is_some_and(|u| u.contains(&json!(url))) {
                    say(true, "it opened a page from the results")
                } else {
                    say(false, "it opened a page that wasn't in the results")
                }
            }
        },
        "answer" if !calls.is_empty() => say(false, "it used a tool for something it should know"),
        "answer" if jsre::test(k["match"].as_str().unwrap_or(""), "i", &text) => say(true, "right answer, no tool needed"),
        "answer" => say(false, "wrong answer"),
        _ => say(true, "no check for this job"),
    }
}

// ---------------------------------------------------------------- the parents' questions and answers

fn letter(i: usize) -> String {
    char::from(b'A' + i as u8).to_string()
}

fn shown_calls(m: &Value) -> Vec<String> {
    m.get("tool_calls").and_then(Value::as_array).into_iter().flatten().map(|c| format!("[calls {} {}]", js::string(c.pointer("/function/name")), js::string(c.pointer("/function/arguments")))).collect()
}

/// council.mjs rankPrompt: one job and its lettered answers, for a parent to rank (or, with no rubric, to flag).
pub fn rank_prompt(job: &Value, answers: &[&Value], rubric: Option<&str>) -> Vec<Value> {
    let shown: String = job["messages"].as_array().into_iter().flatten().map(|m| {
        let calls: String = shown_calls(m).iter().map(|c| format!(" {c}")).collect();
        format!("{}: {}{calls}", js::string(m.get("role")).to_uppercase(), js::string_or_empty(m.get("content")))
    }).collect::<Vec<_>>().join("\n");
    let lines = answers.iter().enumerate().map(|(i, a)| {
        let mut parts = vec![js::string_or_empty(a.get("content"))];
        parts.extend(shown_calls(a));
        parts.retain(|p| !p.is_empty());
        format!("--- Answer {} ---\n{}", letter(i), js::slice(&parts.join("\n"), 6000))
    }).collect::<Vec<_>>().join("\n\n");
    let ask = match rubric {
        None => format!("{CHECK_RUBRIC}\nReply with JSON only: {{\"flagged\": [\"B\"], \"why\": {{\"B\": \"one line\"}}}} (an empty list when none)."),
        Some(r) => format!("{r}\nScore each answer 0 to 10 and rank them best first. Reply with JSON only: {{\"ranking\": [\"B\",\"A\"], \"scores\": {{\"A\": 6, \"B\": 9}}, \"why\": {{\"A\": \"one line\"}}}}."),
    };
    vec![
        json!({ "role": "system", "content": "You grade answers written by a smaller AI assistant so it can learn. Be strict and fair. Answer with JSON only." }),
        json!({ "role": "user", "content": format!("THE JOB\n{}\n\nTHE ANSWERS\n{lines}\n\n{ask}", js::slice(&shown, 8000)) }),
    ]
}

/// council.mjs readVerdict: the JSON in a parent's reply, past its thinking and any words around it.
pub fn read_verdict(text: &str) -> Option<Value> {
    let t = crate::lab_play::no_think(text);
    let (a, b) = (t.find('{')?, t.rfind('}')?);
    serde_json::from_str::<Value>(t.get(a..=b)?).ok().filter(Value::is_object)
}

/// The place in the list a letter names.
fn at(l: &str) -> Option<usize> {
    let c = l.trim().bytes().next()?.to_ascii_uppercase();
    c.is_ascii_uppercase().then(|| (c - b'A') as usize)
}

// ---------------------------------------------------------------- asking a model

/// One run's way to its models, and what they have cost.
struct Money<'a> {
    ctx: &'a Ctx<'a>,
    desk: &'a Desk,
    /// Paid replies so far.
    replies: f64,
    /// The rented machines in the plan, with what each had cost before this run.
    machines: Vec<(Value, f64)>,
    /// Serverless endpoints already woken.
    woken: Vec<String>,
}

fn words(f: Fail) -> String {
    match f {
        Fail::Stopped => crate::lab_cut::STOPPED.into(),
        Fail::Lost(m) | Fail::Server(m) => m,
    }
}

struct Ask<'a> {
    who: &'a str,
    url: &'a str,
    model: &'a str,
    messages: &'a [Value],
    tools: Option<&'a Value>,
    temperature: f64,
    think: Think,
    max: u64,
}

impl Money<'_> {
    fn cost(&self) -> f64 {
        self.replies + self.machines.iter().map(|(r, before)| (self.desk.rentals().machine_cost(self.desk, r) - before).max(0.0)).sum::<f64>()
    }

    /// lab-agents.js agentCaller: asks one model once.
    fn ask(&mut self, q: &Ask) -> Result<Streamed, String> {
        let cfg = &self.ctx.cfg;
        let stop = self.ctx.stop.flag();
        let mut body = json!({ "messages": q.messages, "temperature": js::num(q.temperature), "max_tokens": q.max });
        if q.temperature > 0.0 {
            body["top_p"] = json!(0.95);
        }
        if let Some(t) = q.tools {
            body["tools"] = t.clone();
        }
        let family_keys = |body: &mut Value, model: &str| {
            let family = family_of(model);
            if let Some(kw) = think_kwargs(family, q.think) {
                body["chat_template_kwargs"] = kw;
            }
            if let Some(e) = think_top(family, q.think) {
                body["reasoning_effort"] = json!(e);
            }
        };
        if q.who == "own" {
            let (port, model) = own(self.ctx.b, cfg)?;
            body["model"] = json!(model);
            body["stream"] = json!(true);
            family_keys(&mut body, &model);
            return stream::chat(port, &body.to_string(), &self.desk.link().wait(), stop, &mut |_| {}).map_err(words);
        }
        let fetch = self.desk.rent_fetch().ok_or("This copy of the app has no connection to the internet set up.")?;
        // remote.rs reads how much to think from these, then writes each service's own keys.
        body["reasoning_effort"] = json!(if q.think == Think::Off { "off" } else { "low" });
        let extra = Extra { plain: false, usage: true, max_tokens: Some(q.max), effort: None };
        let chars = |s: &Streamed| (body["messages"].to_string().len(), s.content.len() + s.reasoning.len() + s.calls.iter().map(|c| c.2.len()).sum::<usize>());
        let go = |r: &Remote| remote::chat(fetch.as_ref(), r, &body, stop, &mut |_| {}).map_err(words);
        if q.who == "address" {
            let r = Remote { name: "The model at that address".into(), base: q.url.into(), key: String::new(), model: if q.model.is_empty() { "model".into() } else { q.model.into() }, style: Style::Open, extra: Extra { plain: true, usage: false, ..extra } };
            return go(&r);
        }
        if q.who == "minimax" {
            let r = Remote { name: "MiniMax".into(), base: MINIMAX.into(), key: self.desk.rent_key(MINIMAX_KEY), model: if q.model.is_empty() { MINIMAX_MODEL.into() } else { q.model.into() }, style: Style::MiniMax, extra };
            let got = go(&r)?;
            let n = |k: &str, chars: usize| got.usage.as_ref().and_then(|u| u[k].as_f64()).unwrap_or((chars as f64 / 4.0).ceil());
            let c = chars(&got);
            self.replies += (n("prompt_tokens", c.0) * MINIMAX_PRICE.0 + n("completion_tokens", c.1) * MINIMAX_PRICE.1) / 1e6;
            return Ok(got);
        }
        if let Some(id) = q.who.strip_prefix("head:") {
            let h = helpers(self.ctx.b, cfg).into_iter().find(|h| h.id == id).ok_or("That cloud helper is off or has no key.")?;
            helper_ok(&h)?;
            let r = Remote { name: h.name.clone(), base: h.base.clone(), key: self.desk.rent_key(&h.key), model: h.model.clone(), style: Style::OpenRouter, extra };
            let got = go(&r)?;
            // The run ends if the service stops saying what a reply cost: the limit couldn't be kept.
            self.replies += got.usage.as_ref().and_then(|u| u["cost"].as_f64()).ok_or_else(|| format!("{} didn't say what the reply cost.", h.name))?;
            return Ok(got);
        }
        let r = rentals(cfg).into_iter().find(|r| q.who.strip_prefix("rental:").is_some_and(|id| r["id"] == id)).ok_or("That rented model isn't in Settings any more.")?;
        if r["service"] == crate::serverless::SERVICE {
            return self.serverless(&r, body, fetch.as_ref());
        }
        let ctx = self.ctx;
        let mut at = self.desk.rentals().remote(self.desk, &r, &ctx.id, stop, &|ev| {
            if let Some(t) = ev["text"].as_str() {
                ctx.say(t);
            }
        })?;
        at.extra.max_tokens = Some(q.max);
        let got = go(&at)?;
        self.replies += self.desk.rentals().used(self.desk, &r, got.usage.as_ref(), chars(&got), &ctx.id, &|_| {});
        Ok(got)
    }

    /// A Lamplight endpoint on RunPod: woken once, then paid by the time each reply takes.
    fn serverless(&mut self, r: &Value, mut body: Value, fetch: &dyn crate::outside::Fetch) -> Result<Streamed, String> {
        use crate::serverless as s;
        let (ctx, stop) = (self.ctx, self.ctx.stop.flag());
        self.desk.rentals().can_start(self.desk, r, 0.0)?;
        let id = js::string(r.get("id"));
        let (at, t) = s::remote_for(&ctx.cfg, &format!("{}{id}", s::PREFIX), &|k| self.desk.rent_key(k))?;
        let first = !self.woken.contains(&id);
        let mut spend = |ms: f64, idle: bool| {
            s::record_chat(&ctx.cfg, &t, ms, idle);
            self.replies += s::estimate(t.per_hour.unwrap_or(0.0), ms, if idle { t.idle_seconds } else { 0.0 });
        };
        if first {
            let started = std::time::Instant::now();
            let woke = s::wake_with(&mut || if stop.load(Ordering::SeqCst) { s::Health::Refused("Stopped.".into()) } else { s::ping_via(fetch, &t.base, &t.key) }, s::WAKE_LIMIT, &|d| std::thread::sleep(d), &mut |_, _| {});
            spend(started.elapsed().as_millis() as f64, true);
            if let s::Woke::NotReady { why, .. } = woke {
                return Err(format!("{} did not start: {why}", t.name));
            }
        }
        // The endpoint is Lamplight, which reads the same keys as here.
        let effort = body["reasoning_effort"].take();
        body.as_object_mut().map(|o| o.remove("reasoning_effort"));
        let think = if effort == "off" { Think::Off } else { Think::On };
        let family = family_of(&at.model);
        if let Some(kw) = think_kwargs(family, think) {
            body["chat_template_kwargs"] = kw;
        }
        if let Some(e) = think_top(family, think) {
            body["reasoning_effort"] = json!(e);
        }
        body["stream"] = json!(true);
        let started = std::time::Instant::now();
        let got = remote::chat(fetch, &at, &body, stop, &mut |_| {}).map_err(words);
        spend(started.elapsed().as_millis() as f64, false);
        if first {
            self.woken.push(id);
        }
        got
    }
}

/// The rented machines let go when the run ends, however it ends.
struct LetGo {
    desk: Desk,
    id: String,
}

impl Drop for LetGo {
    fn drop(&mut self) {
        self.desk.rentals().job_done(&self.desk, &self.id);
    }
}

// ---------------------------------------------------------------- the run

/// The graded answers so far, in the shape the Forge's heal reads (make-pairs.mjs).
#[derive(Default)]
struct Made {
    pairs: Vec<Value>,
    marked: Vec<Value>,
    rewards: Vec<Value>,
    sets: Map<String, Value>,
}

impl Made {
    fn save(&self, out: &Path, report: &Value) -> Result<(), String> {
        std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
        let write = |f: &str, t: String| std::fs::write(out.join(f), t).map_err(|e| format!("The lessons couldn't be saved: {e}"));
        let lines = |rows: &[Value]| rows.iter().map(|r| format!("{r}\n")).collect::<String>();
        write("pairs.jsonl", lines(&self.pairs))?;
        write("kto.jsonl", lines(&self.marked))?;
        write("rewards.jsonl", lines(&self.rewards))?;
        write("toolsets.json", Value::Object(self.sets.clone()).to_string())?;
        write("report.json", serde_json::to_string_pretty(report).unwrap_or_default())?;
        write("pref-info.json", json!({ "kind": "bob", "made": js::iso_time(js::now_ms()), "pairs": self.pairs.len(), "marked": self.marked.len(), "from": { "council": true } }).to_string())
    }
}

struct Graded {
    a: Value,
    ok: bool,
    why: String,
    score: Option<f64>,
}

impl Graded {
    /// A failed check is 0; a pass is the parent's score out of 10, or 0.7 when nobody graded it.
    fn reward(&self) -> f64 {
        match (self.ok, self.score) {
            (false, _) => 0.0,
            (true, None) => 0.7,
            (true, Some(s)) => s / 10.0,
        }
    }
}

fn answer_of(s: Streamed) -> Value {
    let mut a = json!({ "role": "assistant", "content": s.content });
    if !s.reasoning.is_empty() {
        a["reasoning"] = json!(s.reasoning);
    }
    if !s.calls.is_empty() {
        a["tool_calls"] = s.calls.into_iter().map(|(_, n, args)| json!({ "type": "function", "function": { "name": n, "arguments": args } })).collect();
    }
    a
}

/// Which order the parent sees the answers in: shuffled, so the place in the list doesn't sway it.
fn shuffled(n: usize) -> Vec<usize> {
    let mut o: Vec<usize> = (0..n).collect();
    let r = crate::agent::live::random_bytes(n);
    for i in (1..n).rev() {
        o.swap(i, r[i] as usize % (i + 1));
    }
    o
}

fn work(ctx: &Ctx, plan: &Plan, jobs: &[Value], out: &Path, exec: &dyn Exec) -> Result<Value, String> {
    let desk = ctx.b.desk().clone();
    let _go = LetGo { desk: desk.clone(), id: ctx.id.clone() };
    let machines = rentals(&ctx.cfg)
        .into_iter()
        .filter(|r| std::iter::once(&plan.child).chain(plan.parents.iter().map(|p| &p.who)).any(|w| w.strip_prefix("rental:").is_some_and(|id| r["id"] == id)))
        .map(|r| {
            let before = desk.rentals().machine_cost(&desk, &r);
            (r, before)
        })
        .collect();
    let mut money = Money { ctx, desk: &desk, replies: 0.0, machines, woken: vec![] };
    let mut made = Made::default();
    let mut by_group: Map<String, Value> = Map::new();
    let mut by_parent: Map<String, Value> = Map::new();
    let (mut done, mut skipped, mut ended, mut why_skipped) = (0usize, 0usize, String::new(), String::new());
    let over = |m: &Money| is_paid(plan) && m.cost() >= plan.cap;
    let capped = || format!("It reached the ${} limit.", js::num_text(plan.cap));
    ctx.set("ask", "running", None);
    let langs: Vec<Lang> = jobs.iter().filter(|j| j["check"]["kind"] == "code").map(|j| if j["check"]["lang"] == "js" { Lang::Javascript } else { Lang::Python }).collect();
    for lang in [Lang::Python, Lang::Javascript].into_iter().filter(|l| langs.contains(l)) {
        ctx.progress(0.0, Some("Getting the code sandbox ready"));
        while exec.ready(lang) == Ready::SettingUp && !ctx.stopped() {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    let report = |made: &Made, done: usize, skipped: usize, cost: f64, ended: &str, g: &Map<String, Value>, p: &Map<String, Value>| {
        json!({
            "pairs": made.pairs.len(), "marked": made.marked.len(), "done": done, "jobs": jobs.len(), "skipped": skipped, "cost": js::round(cost * 10000.0) / 10000.0, "cap": plan.cap,
            "ended": ended, "byGroup": g, "byParent": p, "set": out.file_name().map(|n| n.to_string_lossy().into_owned()), "folder": js::ps(out),
        })
    };
    'jobs: for (n, job) in jobs.iter().enumerate() {
        if ctx.stopped() {
            break;
        }
        let g = js::string(job.get("group"));
        let label = group(&g).map_or("", |g| g.label);
        let pc = n as f64 / jobs.len().max(1) as f64 * 100.0;
        ctx.progress(pc, Some(&format!("Job {} of {}: the child answers ({label})", n + 1, jobs.len())));
        let messages = job["messages"].as_array().cloned().unwrap_or_default();
        let tools = job.get("tools").filter(|t| t.as_array().is_some_and(|a| !a.is_empty()));
        let mut graded = vec![];
        for _ in 0..plan.answers {
            if over(&money) {
                ended = capped();
                break 'jobs;
            }
            let q = Ask { who: &plan.child, url: &plan.child_url, model: &plan.child_model, messages: &messages, tools, temperature: 1.0, think: Think::Off, max: CHILD_TOKENS };
            let a = match money.ask(&q) {
                Ok(s) => answer_of(s),
                Err(_) if ctx.stopped() => break 'jobs,
                // Nothing made yet: a run that failed. Something made: a run that ended early, kept.
                Err(e) if done == 0 => return Err(format!("The child didn't answer: {}", js::slice(&e, 200))),
                Err(e) => {
                    ended = format!("The child stopped answering: {}", js::slice(&e, 200));
                    break 'jobs;
                }
            };
            let v = gate(job, &a, exec);
            let Some(ok) = v.ok else {
                skipped += 1;
                why_skipped = v.why;
                continue 'jobs;
            };
            graded.push(Graded { a, ok, why: v.why, score: None });
        }
        // Checking parents: a flag turns a pass into a fail.
        for p in plan.parents.iter().filter(|p| p.check) {
            let pass: Vec<usize> = (0..graded.len()).filter(|i| graded[*i].ok).collect();
            if pass.is_empty() {
                break;
            }
            if over(&money) && paid(&p.who) {
                ended = capped();
                break 'jobs;
            }
            let shown: Vec<&Value> = pass.iter().map(|i| &graded[*i].a).collect();
            let v = parent(&mut money, p, &rank_prompt(job, &shown, None), &mut by_parent, |v| v["flagged"].is_array());
            for l in v.iter().flat_map(|v| v["flagged"].as_array().into_iter().flatten()).filter_map(Value::as_str) {
                if let Some(i) = at(l).and_then(|i| pass.get(i)) {
                    let why = v.as_ref().map(|v| js::string_or_empty(v["why"].get(l))).unwrap_or_default();
                    graded[*i].ok = false;
                    graded[*i].why = format!("{} flagged it: {}", p.name, js::slice(&why, 160));
                }
            }
        }
        // The one parent in charge of this kind of job ranks what passed.
        let pass: Vec<usize> = (0..graded.len()).filter(|i| graded[*i].ok).collect();
        let judge = plan.parents.iter().find(|p| !p.check && p.jobs.contains(&g));
        if let Some(p) = judge.filter(|_| pass.len() >= 2 && !ctx.stopped()) {
            if over(&money) && paid(&p.who) {
                ended = capped();
                break 'jobs;
            }
            ctx.progress(pc, Some(&format!("Job {} of {}: {} grades {} answers", n + 1, jobs.len(), p.name, pass.len())));
            let order = shuffled(pass.len());
            let shown: Vec<&Value> = order.iter().map(|i| &graded[pass[*i]].a).collect();
            let v = parent(&mut money, p, &rank_prompt(job, &shown, group(&g).map(|g| g.judge)), &mut by_parent, |v| v["scores"].as_object().is_some_and(|s| !s.is_empty()));
            for (l, s) in v.iter().flat_map(|v| v["scores"].as_object().into_iter().flatten()) {
                let s = js::number(Some(s));
                if let Some(i) = at(l).and_then(|i| order.get(i)).filter(|_| s.is_finite()) {
                    graded[pass[*i]].score = Some(s.clamp(0.0, 10.0));
                }
            }
        }
        if ctx.stopped() {
            break;
        }
        let made_pairs = keep(&mut made, job, &g, &graded, judge.map_or("", |p| &p.name));
        done += 1;
        let e = by_group.entry(g).or_insert(json!({ "jobs": 0, "answers": 0, "passed": 0, "pairs": 0 }));
        for (k, n) in [("jobs", 1), ("answers", graded.len()), ("passed", graded.iter().filter(|x| x.ok).count()), ("pairs", made_pairs)] {
            e[k] = json!(e[k].as_u64().unwrap_or(0) + n as u64);
        }
        made.save(out, &report(&made, done, skipped, money.cost(), "", &by_group, &by_parent))?;
    }
    if done == 0 && skipped > 0 && ended.is_empty() && !ctx.stopped() {
        return Err(format!("No job could be checked here: {why_skipped}"));
    }
    if done == 0 {
        return if ended.is_empty() { Err("Nothing was graded.".into()) } else { Err(ended) };
    }
    if ctx.stopped() {
        ended = "You stopped it.".into();
    }
    let rep = report(&made, done, skipped, money.cost(), &ended, &by_group, &by_parent);
    made.save(out, &rep)?;
    if ctx.stopped() {
        // Stopped, not done: the run keeps the report of what was graded.
        ctx.b.lab.update(&ctx.cfg, &ctx.id, |r| r["report"] = rep.clone());
        return Err("You stopped it.".into());
    }
    ctx.set("ask", "done", None);
    Ok(rep)
}

/// One question to a parent. A parent that fails, or answers with something unreadable, is counted and the run goes on.
fn parent(money: &mut Money, p: &Parent, messages: &[Value], by: &mut Map<String, Value>, good: impl Fn(&Value) -> bool) -> Option<Value> {
    let q = Ask { who: &p.who, url: &p.url, model: &p.model, messages, tools: None, temperature: 0.0, think: Think::On, max: PARENT_TOKENS };
    let got = money.ask(&q);
    let v = got.as_ref().ok().and_then(|s| read_verdict(&s.content)).filter(good);
    let e = by.entry(p.name.clone()).or_insert(json!({ "asked": 0, "failed": 0 }));
    e["asked"] = json!(e["asked"].as_u64().unwrap_or(0) + 1);
    if v.is_none() {
        e["failed"] = json!(e["failed"].as_u64().unwrap_or(0) + 1);
        e["why"] = json!(js::slice(&got.err().unwrap_or("its reply had no scores in it".into()), 200));
    }
    v
}

/// One job's graded answers as pairs, marked answers and rewards. Gives how many pairs it made.
fn keep(made: &mut Made, job: &Value, g: &str, graded: &[Graded], judge: &str) -> usize {
    let none = json!([]);
    let tools = job.get("tools").unwrap_or(&none);
    let msgs = job["messages"].as_array().cloned().unwrap_or_default();
    let system = msgs.iter().find(|m| m["role"] == "system").map(|m| js::string_or_empty(m.get("content"))).filter(|s| !s.is_empty()).unwrap_or(SYSTEM.into());
    let hash = crate::hash::md5_hex(format!("{system}{tools}").as_bytes());
    let set = format!("council-{}", &hash[..10]);
    made.sets.insert(set.clone(), json!({ "system": system, "tools": tools }));
    let prompt: Vec<Value> = msgs.into_iter().filter(|m| m["role"] != "system").map(|mut m| {
        if m["role"] == "assistant" {
            m["set"] = json!(set);
        }
        m
    }).collect();
    let id = job["id"].clone();
    let ans = |x: &Graded| {
        let mut a = x.a.clone();
        a["set"] = json!(set);
        json!([a])
    };
    let by = if judge.is_empty() { "checks" } else { judge };
    for (i, x) in graded.iter().enumerate() {
        made.rewards.push(json!({ "idea": id, "group": g, "answer": i, "check": if x.ok { "pass" } else { "fail" }, "why": x.why, "parent": if x.score.is_some() { judge } else { "" }, "score": x.score, "reward": x.reward() }));
        if !x.ok || x.reward() >= 0.7 {
            made.marked.push(json!({ "idea": id, "source": format!("council:{}", if x.ok { by } else { "checks" }), "prompt": prompt, "answer": ans(x), "ok": x.ok }));
        }
    }
    let mut good: Vec<&Graded> = graded.iter().filter(|x| x.ok).collect();
    good.sort_by(|a, b| b.reward().total_cmp(&a.reward()));
    let mut n = 0;
    if let (Some(best), Some(bad)) = (good.first(), graded.iter().find(|x| !x.ok)) {
        made.pairs.push(json!({ "idea": id, "source": "council:checks", "why": bad.why, "prompt": prompt, "chosen": ans(best), "rejected": ans(bad) }));
        n += 1;
    }
    if let (Some(best), Some(worst)) = (good.first(), good.last()) {
        if best.reward() - worst.reward() >= 0.2 {
            made.pairs.push(json!({ "idea": id, "source": format!("council:{by}"), "why": "ranked lower", "prompt": prompt, "chosen": ans(best), "rejected": ans(worst) }));
            n += 1;
        }
    }
    n
}

// ---------------------------------------------------------------- the routes

/// GET /api/lab/council: the models, the kinds of job, and whether paid parents are allowed.
pub fn get_council(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    if !lab_on(&cfg) {
        return Reply::err(403, "The Lab is off.");
    }
    Reply::ok(json!({
        "allowed": cfg.get("labCouncil") == Some(&json!(true)),
        "agents": agents(b, &cfg),
        "groups": GROUPS.iter().map(|g| json!({ "id": g.id, "label": g.label, "jobs": JOBS.lines().filter(|l| l.contains(&format!("\"group\":\"{}\"", g.id))).count() })).collect::<Vec<_>>(),
        "spend": [2, 5, 20, 50],
    }))
}

/// POST /api/lab/council/{check,start,allow}.
pub fn post_council(b: &Brain, c: &Call) -> Reply {
    if !lab_on(&b.cfg()) {
        return Reply::err(403, "The Lab is off.");
    }
    if !c.local {
        return Reply::err(403, "Teaching with parents can only be started on this computer.");
    }
    let bd = crate::lab_jobs::body(c);
    match c.path.strip_prefix("/api/lab/council/").unwrap_or("") {
        "allow" => {
            let on = get(&bd, "on") == Some(&json!(true));
            match Settings::open(&b.home, &b.machine).save(&json!({ "labCouncil": on })) {
                Ok(_) => Reply::ok(json!({ "allowed": on })),
                Err(e) => Reply::err(400, &e.to_string()),
            }
        }
        "check" => match look(b, &bd) {
            Ok(l) => Reply::ok(json!({ "ok": l.problems.is_empty(), "problems": l.problems, "notes": l.notes, "cost": l.usd })),
            Err(e) => Reply::err(400, &e),
        },
        "start" => crate::lab_play::reply(start(b, &bd)),
        _ => Reply::err(404, "no"),
    }
}

struct Look {
    plan: Plan,
    jobs: Vec<Value>,
    problems: Vec<String>,
    notes: Vec<String>,
    usd: f64,
    caps: Option<Value>,
}

fn look(b: &Brain, bd: &Value) -> Result<Look, String> {
    let cfg = b.cfg();
    let plan = clean_plan(bd.get("plan").unwrap_or(&Value::Null));
    let jobs = read_jobs(&plan)?;
    let mut problems = problems(&plan, &agents(b, &cfg), cfg.get("labCouncil") == Some(&json!(true)));
    if jobs.is_empty() && !plan.groups.is_empty() {
        problems.push("There are no jobs of those kinds in the job set.".into());
    }
    let (usd, unknown) = estimate(&plan, &jobs, &cfg);
    let mut notes = vec![format!("{} jobs, {} answers each from the child.", jobs.len(), plan.answers)];
    if !is_paid(&plan) {
        notes.push("Every model runs on your own computers: nothing to pay.".into());
    } else {
        let guess = if usd > 0.0 { format!("About ${usd:.2}, a guess. ") } else { String::new() };
        let rest = if unknown { "Rented models are counted as they answer. " } else { "" };
        notes.push(format!("{guess}{rest}The run stops at ${}.", js::num_text(plan.cap)));
    }
    if plan.parents.iter().any(|p| p.who == "minimax") {
        notes.push("MiniMax may use what it is sent to improve its own service. Only these test jobs and the child's answers go to it, never your files.".into());
    }
    if jobs.iter().any(|j| j["check"]["kind"] == "code") {
        notes.push("Code answers run in the code sandbox on this computer. Jobs in a language that isn't installed are skipped.".into());
    }
    let caps = caps_needed(b, &cfg, &plan).map(|(caps, said)| {
        notes.push(format!("Start also sets {} in Settings, Rented GPUs, so this run fits.", said.join(", ")));
        caps
    });
    Ok(Look { plan, jobs, problems, notes, usd, caps })
}

fn start(b: &Brain, bd: &Value) -> Result<Value, String> {
    let l = look(b, bd)?;
    if let Some(p) = l.problems.first() {
        return Err(p.clone());
    }
    // Checked before the limits in Settings are touched.
    if b.lab.busy() {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    if let Some(caps) = &l.caps {
        rent::save_caps(b, caps)?;
    }
    let cfg = b.cfg();
    let sets: PathBuf = lab_dir(&cfg).join("protocol").join("pairs");
    let day = crate::lab_play::day(js::now_ms());
    let name = match (l.plan.child.as_str(), own(b, &cfg)) {
        ("own", Ok((_, m))) => crate::agent::live::brain_label(&cfg, &m),
        ("address", _) => "the model at your address".into(),
        (who, _) => rentals(&cfg).iter().find(|r| who.strip_prefix("rental:").is_some_and(|i| r["id"] == i)).map(|r| js::string(r.get("name"))).unwrap_or_default(),
    };
    let mut spec = Spec::new("council", format!("Teach {name} with parents"), json!(l.plan.child), json!(name), vec![("ask".into(), "Answer, check and grade".into())]);
    spec.stopped = "You stopped it. The jobs graded so far are kept in the Forge's preference sets.".into();
    let exec = Real { scratch: "scratch-council", ..Real::new(&b.home.agent_dir, &js::ps(&b.machine.home_dir)) };
    run_job(b, &cfg, spec, move |ctx| work(ctx, &l.plan, &l.jobs, &sets.join(format!("parents-{day}-{}", ctx.id.trim_start_matches("lab-"))), &exec))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::run_code::Output;

    /// A stand-in sandbox: a program passes when it holds "good".
    struct Box_;
    impl Exec for Box_ {
        fn ready(&self, lang: Lang) -> Ready {
            if lang == Lang::Python { Ready::Yes } else { Ready::No("no Node here".into()) }
        }
        fn run(&self, _l: Lang, p: &str) -> Result<Output, String> {
            Ok(Output { code: Some(if p.contains("good") { 0 } else { 1 }), stderr: "Trace\nAssertionError: nope".into(), ..Default::default() })
        }
    }

    fn list() -> Vec<Value> {
        vec![
            json!({ "id": "own", "ready": true, "teachOk": true }),
            json!({ "id": "minimax", "ready": true, "teachOk": true }),
            json!({ "id": "rental:abc123", "ready": true, "teachOk": false, "teachWhy": CLAUDE }),
        ]
    }

    fn plan() -> Value {
        json!({ "child": { "who": "own" }, "cap": 3, "parents": [{ "who": "minimax", "jobs": ["code", "lookup"] }] })
    }

    #[test]
    fn a_plan_says_what_stops_it() {
        let p = clean_plan(&plan());
        assert_eq!((p.answers, p.parents[0].name.as_str()), (4, "MiniMax M4"));
        assert_eq!(problems(&p, &list(), true), Vec::<String>::new());
        assert!(problems(&p, &list(), false)[0].contains("Let the Lab pay"));
        let has = |change: &dyn Fn(&mut Value), words: &str| {
            let mut v = plan();
            change(&mut v);
            let got = problems(&clean_plan(&v), &list(), true);
            assert!(got.iter().any(|x| x.contains(words)), "{words}: {got:?}");
        };
        has(&|v| v["cap"] = json!(0), "most this run may spend");
        has(&|v| v["child"] = json!({}), "Pick the model to teach");
        has(&|v| v["parents"][0]["jobs"] = json!(["code"]), "No parent grades Looking things up");
        has(&|v| v["parents"].as_array_mut().unwrap().push(json!({ "who": "own", "jobs": ["code"] })), "two parents (Parent 1 (MiniMax M4) and Parent 2");
        has(&|v| v["parents"][0] = json!({ "who": "rental:abc123", "jobs": ["code", "lookup"] }), "Anthropic");
        for (url, words) in [("https://api.anthropic.com/v1", "Claude"), ("https://generativelanguage.googleapis.com/v1", "Gemini"), ("https://api.openai.com/v1", "OpenAI"), ("https://api.x.ai/v1", "Grok"), ("https://openrouter.ai/api/v1", "OpenRouter"), ("nowhere", "give its address")] {
            has(&|v| v["parents"][0] = json!({ "who": "address", "url": url, "jobs": ["code", "lookup"] }), words);
        }
        let free = clean_plan(&json!({ "child": { "who": "own" }, "parents": [{ "who": "address", "url": "http://127.0.0.1:8081/v1/", "jobs": ["code", "lookup"] }] }));
        assert_eq!(problems(&free, &list(), false), Vec::<String>::new(), "nothing paid needs no switch and no limit");
    }

    #[test]
    fn who_may_teach() {
        for (s, m) in [("openrouter", "anthropic/claude-opus"), ("openrouter", "google/gemini-4"), ("other", "gpt-6"), ("openai", "x"), ("openrouter", "x-ai/grok-5")] {
            assert!(!teach_why(s, m).is_empty(), "{m}");
        }
        for m in ["google/gemma-4", "openai/gpt-oss-120b", "zai/glm-5.3", "qwen4"] {
            assert_eq!(teach_why("openrouter", m), "", "{m}");
        }
    }

    #[test]
    fn the_starter_jobs_all_have_checks_and_held_out_tests_never_teach() {
        let mut p = clean_plan(&plan());
        let jobs = read_jobs(&p).unwrap();
        assert_eq!(jobs.len(), 16);
        assert!(jobs.iter().all(|j| j["check"]["kind"].is_string()));
        p.groups = vec!["code".into()];
        assert_eq!(read_jobs(&p).unwrap().len(), 8);
        p.jobs = "my-held-out.jsonl".into();
        assert!(read_jobs(&p).unwrap_err().contains("never used to teach"));
        let (usd, _) = estimate(&clean_plan(&plan()), &jobs, &json!({}));
        assert!(usd > 0.0 && usd < 1.0, "{usd}");
    }

    #[test]
    fn answers_are_checked_before_a_parent_sees_them() {
        let jobs = read_jobs(&clean_plan(&plan())).unwrap();
        let job = |id: &str| jobs.iter().find(|j| j["id"] == id).unwrap();
        let g = |id: &str, a: Value| gate(job(id), &a, &Box_);
        let call = |n: &str, a: Value| json!({ "content": "", "tool_calls": [{ "function": { "name": n, "arguments": a.to_string() } }] });
        assert_eq!(g("council-code-py-slug", json!({ "content": "Here:\n```python\ngood\n```\nDone." })).ok, Some(true));
        assert_eq!(g("council-code-py-slug", json!({ "content": "```python\nbad\n```" })).why, "the hidden tests fail: AssertionError: nope");
        assert_eq!(g("council-code-py-slug", json!({ "content": "Use a regex." })).why, "it gave no code block");
        assert_eq!(g("council-code-js-lru", json!({ "content": "```js\ngood\n```" })).ok, None, "no Node: skipped, not failed");
        assert_eq!(g("council-code-py-slug", json!({ "content": "<think>hm" })).why, "its thinking never closed");
        assert_eq!(g("council-lookup-godot", call("web_search", json!({ "query": "godot" }))).ok, Some(true));
        assert!(g("council-lookup-godot", call("web_search", json!({}))).why.contains("missing query"));
        assert!(g("council-lookup-godot", call("rm", json!({}))).why.contains("wasn't given"));
        assert_eq!(g("council-lookup-godot", json!({ "content": "4.2" })).ok, Some(false));
        assert_eq!(g("council-lookup-open-godot", call("fetch_page", json!({ "url": "https://godotengine.org/releases/" }))).ok, Some(true));
        assert_eq!(g("council-lookup-open-godot", call("fetch_page", json!({ "url": "https://example.com" }))).ok, Some(false));
        assert_eq!(g("council-lookup-paris", json!({ "content": "Paris." })).ok, Some(true));
        assert_eq!(g("council-lookup-paris", call("web_search", json!({ "query": "x" }))).ok, Some(false));
    }

    #[test]
    fn a_verdict_is_read_past_thinking_and_words() {
        assert_eq!(read_verdict("<think>A {</think>Sure: {\"scores\":{\"B\":9}} ok").unwrap()["scores"]["B"], 9);
        assert_eq!(read_verdict("B is best"), None);
        let mut o = shuffled(6);
        o.sort();
        assert_eq!(o, [0, 1, 2, 3, 4, 5]);
    }
}
