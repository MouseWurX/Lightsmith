// Bringing in an n8n workflow (its exported JSON, or a template from the n8n community) as a routine:
// public/n8n-import.js importN8n, reportLines and their helpers. No n8n runs here: each n8n step becomes the routine
// steps that match it, and everything else becomes a "Needs replacing" step that keeps the routine from running until a
// person swaps it. An import always comes in switched off and needs an OK like any routine. Keys and sign-ins never
// come along (n8n doesn't put them in the file, and the names of the ones it used are dropped).
//
// The mapping is Bob's, step for step (tests/n8n_import.rs compares it with recordings of his). The words of the report
// are Lightsmith's: the names its Routines page shows, and "step" for Bob's "box". Two differences besides: a formula
// that points at a value the start doesn't have stays marked as a formula (Bob writes a wire to a pin named "null"), and
// an odd rule or test that is null is skipped (Bob's import fails on it).

use crate::agent::jsre;
use crate::js::{self, truthy};
use crate::routines::{clean_routine, exec_outs, outs_of, tables, tool_def};
use crate::saving::compact;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The biggest file that comes in, in UTF-16 units (the biggest community templates are about 200 KB).
pub const MAX_IMPORT: usize = 900 * 1024;

/// The name steps with no start of their own hang from (no n8n step can have it).
const START: &str = "\u{0}start";
const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// Steps that only move data along and mean nothing in a routine: they are left out and the wires go straight through.
/// The words are said on the report (none: not worth saying).
fn pass_why(t: &str) -> Option<&'static str> {
    Some(match t {
        "noOp" | "merge" | "executionData" | "debugHelper" => "",
        "respondToWebhook" => "It answered the web call that started it. There is no web call to answer here.",
        "extractFromFile" => "\"Read a file\" already gives the words in a file.",
        "readPDF" => "\"Read a file\" already reads PDFs.",
        "markdown" => "\"Read a web page\" already gives a page as plain words.",
        "html" | "htmlExtract" => "It picked parts of a page with CSS selectors. Here all the page's words are kept.",
        "convertToFile" => "Text is saved to a file directly.",
        "moveBinaryData" => "Text is passed along directly.",
        "aggregate" => "It gathered the items into one. Here the data is already one piece of text (inside a For each, add each item to a file instead).",
        _ => return None,
    })
}

const TRIGGERS: &[&str] = &["manualTrigger", "start", "scheduleTrigger", "cron", "interval", "gmailTrigger", "emailReadImap", "microsoftOutlookTrigger", "localFileTrigger", "webhook", "formTrigger", "chatTrigger", "executeWorkflowTrigger", "errorTrigger", "n8nTrigger", "workflowTrigger", "rssFeedReadTrigger"];
const TIMES: &[&str] = &["scheduleTrigger", "cron", "interval"];
const MAILS: &[&str] = &["gmailTrigger", "emailReadImap", "microsoftOutlookTrigger"];
const AI_STEPS: &[&str] = &["agent", "chainLlm", "chainSummarization", "chainRetrievalQa", "informationExtractor", "textClassifier", "sentimentAnalysis", "openAi", "anthropic", "googleGemini", "ollama", "mistralAi"];

fn is_trigger_type(t: &str) -> bool {
    TRIGGERS.contains(&t) || t.ends_with("Trigger")
}

/// Sub-parts of an AI step (they hang off it with "ai_" wires): the Ask the model step uses the local model instead.
fn ai_part(t: &str) -> bool {
    ["lmChat", "lmOpenAi", "lmCohere", "lmOllama", "embeddings", "memory", "outputParser", "textSplitter", "documentDefaultDataLoader", "documentBinaryInputLoader", "documentJsonInputLoader", "vectorStore", "retriever", "rerank", "tool", "mcpClientTool"].iter().any(|p| t.starts_with(p))
}

/// "googleSheets" as "Google Sheets".
fn service_words(t: &str) -> String {
    let mut out = String::new();
    let mut prev = ' ';
    for c in t.chars() {
        if prev.is_ascii_lowercase() && c.is_ascii_uppercase() {
            out.push(' ');
        }
        let starts = js::word(c) && !js::word(prev);
        out.push(if starts { c.to_ascii_uppercase() } else { c });
        prev = c;
    }
    out
}

// ---- n8n's settings, read ----

/// str: a setting as text; a picked item ({ __rl, value }) by its value.
fn text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(x @ (Value::Object(_) | Value::Array(_))) => {
            if truthy(x.get("__rl")) {
                nn(x.get("value")).map(|y| js::string(Some(y))).unwrap_or_default()
            } else {
                compact(x)
            }
        }
        x => js::string(x),
    }
}

/// `v ?? undefined`.
fn nn(v: Option<&Value>) -> Option<&Value> {
    v.filter(|x| !x.is_null())
}
/// `v || undefined`.
fn some(v: Option<&Value>) -> Option<&Value> {
    v.filter(|x| truthy(Some(x)))
}
/// `Number(v) || other`.
fn num_or(v: Option<&Value>, other: f64) -> f64 {
    let n = js::number(v);
    if n.is_nan() || n == 0.0 {
        other
    } else {
        n
    }
}
fn list(v: Option<&Value>) -> Option<&Vec<Value>> {
    v.and_then(Value::as_array)
}
fn is(v: Option<&Value>, t: &str) -> bool {
    v.and_then(Value::as_str) == Some(t)
}

fn two(n: f64) -> String {
    format!("{:0>2}", js::num_text(n))
}
fn hour(v: Option<&Value>) -> String {
    two(num_or(v, 0.0).min(23.0))
}
fn minute(v: Option<&Value>) -> String {
    two(num_or(v, 0.0).clamp(0.0, 59.0))
}
fn day(n: f64) -> Option<&'static str> {
    let d = n % 7.0;
    (d >= 0.0 && d.fract() == 0.0).then(|| DAYS[d as usize])
}

const FIVE: &str = "Routines run at most every 5 minutes.";

fn every(mins: f64) -> Value {
    json!({ "type": "interval", "everyMinutes": js::num(mins.max(5.0)) })
}

/// scheduleFields: a time start's fields, and what to say about it.
fn schedule_fields(t: &str, p: &Value) -> (Value, String) {
    let slow = |m: f64| if m < 5.0 { FIVE.to_string() } else { String::new() };
    if t == "interval" {
        let unit = match some(p.get("unit")).map(|u| js::string(Some(u))).as_deref() {
            Some("minutes") => 1.0,
            Some("hours") => 60.0,
            Some("days") => 1440.0,
            _ => 1.0 / 60.0,
        };
        let mins = js::round(num_or(p.get("interval"), 1.0) * unit);
        return (every(mins), slow(mins));
    }
    if t == "cron" {
        let none = json!({});
        let it = some(list(js::at(p, &["triggerTimes", "item"])).and_then(|l| l.first())).unwrap_or(&none);
        let hm = format!("{}:{}", hour(it.get("hour")), minute(it.get("minute")));
        return match it.get("mode").and_then(Value::as_str).unwrap_or("") {
            "everyWeek" => (json!({ "type": "weekly", "at": hm, "days": day(js::number(it.get("weekday"))).unwrap_or("mon") }), String::new()),
            "everyHour" => (every(60.0), "It runs every 60 minutes (not on the minute it did in n8n).".into()),
            "everyMinute" => (every(5.0), FIVE.into()),
            "everyX" => {
                let mins = num_or(it.get("value"), 1.0) * if is(it.get("unit"), "hours") { 60.0 } else { 1.0 };
                (every(mins), slow(mins))
            }
            "custom" => cron_fields(&js::string_or_empty(it.get("cronExpression"))),
            _ => (json!({ "type": "daily", "at": hm }), String::new()),
        };
    }
    let none = json!({});
    let all = list(js::at(p, &["rule", "interval"]));
    let r = some(all.and_then(|l| l.first())).unwrap_or(&none);
    let field = some(r.get("field")).map(|f| js::string(Some(f))).unwrap_or_else(|| "days".into());
    let hm = format!("{}:{}", hour(r.get("triggerAtHour")), minute(r.get("triggerAtMinute")));
    let many = if all.map_or(0, Vec::len) > 1 { " It had more than one time in n8n; only the first came across." } else { "" };
    match field.as_str() {
        "seconds" | "minutes" => {
            let mins = if field == "seconds" { 1.0 } else { num_or(r.get("minutesInterval"), 5.0) };
            (every(mins), slow(mins) + many)
        }
        "hours" => {
            let h = num_or(r.get("hoursInterval"), 1.0);
            (json!({ "type": "interval", "everyMinutes": js::num(60.0 * h) }), format!("It runs every {} hour(s) from when it's switched on.{many}", js::num_text(h)))
        }
        "weeks" => {
            let d: Vec<&str> = match list(r.get("triggerAtDay")) {
                Some(l) => l.iter().filter_map(|x| day(js::number(Some(x)))).collect(),
                None => vec!["mon"],
            };
            let d = if d.is_empty() { vec!["mon"] } else { d };
            let why = if js::number(r.get("weeksInterval")) > 1.0 { format!("It runs every week, not every {} weeks.", js::string(r.get("weeksInterval"))) } else { String::new() };
            (json!({ "type": "weekly", "at": hm, "days": d.join(", ") }), why + many)
        }
        "months" => (json!({ "type": "daily", "at": hm }), format!("Routines don't have a monthly start yet, so it runs every day: add an If on the date, or change it.{many}")),
        "cronExpression" => {
            let (f, why) = cron_fields(&js::string_or_empty(r.get("expression")));
            (f, why + many)
        }
        _ => {
            let why = if js::number(r.get("daysInterval")) > 1.0 { format!("It runs every day, not every {} days.", js::string(r.get("daysInterval"))) } else { String::new() };
            (json!({ "type": "daily", "at": hm }), why + many)
        }
    }
}

/// cronFields: the simple cron lines ("m h * * dow"); any other runs every day and says so.
fn cron_fields(expr: &str) -> (Value, String) {
    let mut parts: Vec<&str> = js::trim(expr).split(js::is_js_space).filter(|x| !x.is_empty()).collect();
    if parts.len() == 6 {
        parts.remove(0);
    }
    let part = |i: usize| parts.get(i).copied().unwrap_or("");
    let (m, h, dom, mon, dow) = (part(0), part(1), part(2), part(3), part(4));
    let digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    let ok = |x: &str| x.len() <= 2 && digits(x);
    let step = |x: &str| x.strip_prefix("*/").filter(|n| digits(n)).map(js::str_number);
    if let (Some(n), "*") = (step(m), h) {
        return (every(n), String::new());
    }
    if let (true, Some(n)) = (ok(m), step(h)) {
        return (json!({ "type": "interval", "everyMinutes": js::num(60.0 * n) }), String::new());
    }
    let at = || format!("{}:{}", hour(Some(&json!(h))), minute(Some(&json!(m))));
    if ok(m) && ok(h) && dom == "*" && mon == "*" {
        if dow.is_empty() || dow == "*" {
            return (json!({ "type": "daily", "at": at() }), String::new());
        }
        let mut days = Vec::new();
        for x in dow.split(',') {
            let b = x.as_bytes();
            if b.len() == 3 && b[0].is_ascii_digit() && b[1] == b'-' && b[2].is_ascii_digit() {
                days.extend((b[0] - b'0'..=b[2] - b'0').filter_map(|d| day(f64::from(d))));
            } else {
                days.extend(day(js::str_number(x)));
            }
        }
        if !days.is_empty() {
            return (json!({ "type": "weekly", "at": at(), "days": days.join(", ") }), String::new());
        }
    }
    let at = if ok(h) && ok(m) { at() } else { "09:00".into() };
    (json!({ "type": "daily", "at": at }), format!("Its timing (\"{}\") can't be copied, so it runs every day. Set the time you want.", js::slice(expr, 40)))
}

/// setPairs: Set / Edit Fields as [name, value] pairs, whatever the version.
fn set_pairs(p: &Value) -> Vec<(String, Option<Value>)> {
    let named = |l: &[Value], f: &dyn Fn(&Value) -> (String, Option<Value>)| l.iter().filter(|x| truthy(x.get("name"))).map(f).collect::<Vec<_>>();
    let name = |x: &Value| js::string(x.get("name"));
    if let Some(a) = list(js::at(p, &["assignments", "assignments"])) {
        return named(a, &|x| {
            let n = name(x);
            (n.strip_prefix('=').unwrap_or(&n).to_string(), x.get("value").cloned())
        });
    }
    if let Some(a) = list(js::at(p, &["fields", "values"])) {
        return named(a, &|x| (name(x), ["stringValue", "numberValue", "booleanValue"].iter().find_map(|k| nn(x.get(k))).or(x.get("value")).cloned()));
    }
    if let Some(v @ (Value::Object(_) | Value::Array(_))) = p.get("values") {
        return js::spread(Some(v)).values().filter_map(Value::as_array).flat_map(|a| named(a, &|x| (name(x), x.get("value").cloned()))).collect();
    }
    if let Some(Value::String(t)) = p.get("jsonOutput") {
        return vec![("json".into(), Some(json!(t)))];
    }
    Vec::new()
}

/// One n8n test as an If step: what it looks at, the test, its other side, whether yes and no swap, and what to say.
struct Cond {
    value: Option<Value>,
    test: &'static str,
    with: Option<Value>,
    flip: bool,
    why: String,
    /// Switch: which way out it is.
    out: usize,
}

fn one_cond(left: Option<&Value>, op: Option<&Value>, right: Option<&Value>, kind: &str) -> Cond {
    let name = js::string(op);
    let (test, flip, near) = match name.as_str() {
        "equals" if kind == "boolean" => ("yes", js::string(right) == "false", ""),
        "equals" | "equal" => ("equals", false, ""),
        "notEquals" | "notEqual" => ("equals", true, ""),
        "contains" => ("contains", false, ""),
        "notContains" => ("contains", true, ""),
        "empty" | "isEmpty" | "notExists" => ("empty", false, ""),
        "notEmpty" | "isNotEmpty" | "exists" => ("notEmpty", false, ""),
        "gt" | "larger" => ("more", false, ""),
        "lt" | "smaller" => ("less", false, ""),
        "gte" | "largerEqual" => ("less", true, ""),
        "lte" | "smallerEqual" => ("more", true, ""),
        "true" => ("yes", false, ""),
        "false" => ("yes", true, ""),
        "startsWith" => ("contains", false, "starts with"),
        "endsWith" => ("contains", false, "ends with"),
        "regex" => ("contains", false, "matches a pattern"),
        "notStartsWith" => ("contains", true, "doesn't start with"),
        "notEndsWith" => ("contains", true, "doesn't end with"),
        "notRegex" => ("contains", true, "doesn't match a pattern"),
        "lengthEquals" => ("equals", false, "has a length of"),
        _ => {
            return Cond { value: left.cloned(), test: "notEmpty", with: None, flip: false, why: format!("Its test \"{name}\" isn't available here, so it only checks the value isn't empty. Fix the If step."), out: 0 };
        }
    };
    let with = ["contains", "equals", "more", "less"].contains(&test).then(|| nn(right).cloned().unwrap_or(json!("")));
    Cond { value: left.cloned(), test, with, flip, why: if near.is_empty() { String::new() } else { format!("Its test \"{near}\" became \"{test}\". Check it.") }, out: 0 }
}

fn conditions(p: &Value) -> Vec<Cond> {
    let Some(c) = p.get("conditions") else { return Vec::new() };
    if let Some(l) = list(c.get("conditions")) {
        return l.iter().map(|x| one_cond(x.get("leftValue"), js::at(x, &["operator", "operation"]), x.get("rightValue"), js::at(x, &["operator", "type"]).and_then(Value::as_str).unwrap_or(""))).collect();
    }
    let equal = json!("equal");
    ["string", "number", "boolean", "dateTime"].iter().flat_map(|k| list(c.get(k)).into_iter().flatten().map(|x| one_cond(x.get("value1"), Some(some(x.get("operation")).unwrap_or(&equal)), x.get("value2"), k)).collect::<Vec<_>>()).collect()
}

fn switch_rules(p: &Value) -> Vec<Cond> {
    if let Some(l) = list(js::at(p, &["rules", "values"])) {
        return l
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                let mut cs = conditions(r);
                if cs.is_empty() {
                    return None;
                }
                let many = cs.len() > 1;
                let mut c = cs.remove(0);
                c.out = i;
                if many {
                    c.why = "A way with more than one test kept only its first test.".into();
                }
                Some(c)
            })
            .collect();
    }
    let Some(l) = list(js::at(p, &["rules", "rules"])) else { return Vec::new() };
    let equal = json!("equal");
    let none = json!("");
    let left = nn(p.get("value1")).or(nn(p.get("value"))).unwrap_or(&none);
    let kind = some(p.get("dataType")).map(|k| js::string(Some(k))).unwrap_or_else(|| "string".into());
    l.iter()
        .enumerate()
        .map(|(i, r)| {
            let mut c = one_cond(Some(left), Some(some(r.get("operation")).unwrap_or(&equal)), nn(r.get("value2")).or(r.get("value")), &kind);
            let out = nn(r.get("output")).map_or(i as f64, |o| js::number(Some(o)));
            c.out = if out >= 0.0 && out < 1000.0 && out.fract() == 0.0 { out as usize } else { i };
            c
        })
        .collect()
}

// ---- The import ----

struct Step {
    name: String,
    kind: String,
    v: f64,
    p: Value,
    x: f64,
    y: f64,
    off: bool,
    on_error: String,
}

/// A pin a wire leaves by: the step's id and the pin.
type Exit = (String, String);

/// What is filled in once every step has its id: formulas point at other steps.
enum Fill {
    None,
    Texts(Vec<(String, Option<Value>)>),
    Ifs(Vec<(String, Cond)>),
    Stop(String, Option<Value>),
    Tool(String, Vec<(&'static str, Option<Value>)>),
    Brain { id: String, kind: String, question: String, sys: Option<Value>, prompt: Option<Value> },
    Sort { id: String, groups: Vec<String>, prompt: Option<Value> },
    /// Split into lines: the words of the step before.
    Lines(String),
}

/// How an n8n step came across. `entry`: the step its input goes to. `exits[i]`: where n8n's output i leaves. `pass`:
/// left out, wires go through. `at`: the step whose values stand for this step's data.
struct Mapped {
    entry: Option<String>,
    exits: Vec<Vec<Exit>>,
    at: Option<String>,
    pass: bool,
    why: &'static str,
    todo: String,
    fields: Option<Vec<(String, String)>>,
    keep_rest: bool,
    /// Its data is the start's (the time the routine started).
    from_start: bool,
    fill: Fill,
}

impl Mapped {
    fn new(entry: &str, exits: Vec<Vec<Exit>>, at: Option<&str>) -> Mapped {
        Mapped { entry: Some(entry.into()), exits, at: at.map(String::from), pass: false, why: "", todo: String::new(), fields: None, keep_rest: false, from_start: false, fill: Fill::None }
    }
    fn pass(why: &'static str) -> Mapped {
        Mapped { entry: None, pass: true, why, ..Mapped::new("", Vec::new(), None) }
    }
}

struct Wire {
    from: String,
    out: String,
    to: String,
}

struct Import {
    steps: Vec<Rc<Step>>,
    index: HashMap<String, usize>,
    outs: Vec<(String, Vec<Vec<String>>)>,
    parents: HashMap<String, Vec<String>>,
    /// AI steps that had tools hung on them.
    ai_tools: HashMap<String, Vec<String>>,
    nodes: Vec<Value>,
    wires: Vec<Wire>,
    used: HashSet<(String, String)>,
    min: (f64, f64),
    seq: usize,
    map: HashMap<String, Mapped>,
    trig: String,
    changed: Vec<Value>,
    todo: Vec<Value>,
    dropped: Vec<Value>,
}

fn exit(id: &str, out: &str) -> Exit {
    (id.into(), out.into())
}

impl Import {
    fn step(&self, name: &str) -> Option<&Rc<Step>> {
        self.index.get(name).map(|i| &self.steps[*i])
    }
    fn outs_of(&self, name: &str) -> &[Vec<String>] {
        self.outs.iter().find(|(n, _)| n == name).map_or(&[], |(_, l)| l)
    }
    fn changed(&mut self, step: &str, text: impl Into<String>) {
        self.changed.push(json!({ "step": step, "text": text.into() }));
    }
    fn dropped(&mut self, step: &str, text: &str) {
        if !text.is_empty() {
            self.dropped.push(json!({ "step": step, "text": text }));
        }
    }
    fn new_id(&mut self) -> String {
        self.seq += 1;
        format!("n{}", self.seq)
    }
    fn add(&mut self, s: &Step, kind: &str, f: Value, dx: f64, dy: f64) -> String {
        let id = self.new_id();
        let x = js::round((s.x - self.min.0) * 1.35 + 40.0 + dx);
        let y = js::round((s.y - self.min.1) * 1.5 + 40.0 + dy);
        self.nodes.push(json!({ "id": id, "kind": kind, "x": js::num(x), "y": js::num(y), "f": f, "note": js::slice(&s.name, 300) }));
        id
    }
    fn node(&self, id: &str) -> Option<&Value> {
        self.nodes.iter().find(|n| n["id"] == id)
    }
    fn set(&mut self, id: &str, key: &str, v: Value) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n["id"] == id) {
            n["f"][key] = v;
        }
    }
    fn link(&mut self, from: &str, out: &str, to: &str) {
        self.wires.push(Wire { from: from.into(), out: out.into(), to: to.into() });
    }

    /// Every step a step leads to, itself included.
    fn reach(&self, from: &[String]) -> HashSet<String> {
        let mut seen = HashSet::new();
        let mut stack = from.to_vec();
        while let Some(n) = stack.pop() {
            if seen.insert(n.clone()) {
                stack.extend(self.outs_of(&n).iter().flatten().cloned());
            }
        }
        seen
    }

    fn trigger_node(&mut self, s: &Step) -> String {
        let (p, t) = (&s.p, s.kind.as_str());
        if TIMES.contains(&t) {
            let (f, why) = schedule_fields(t, p);
            let id = self.add(s, "trigger.time", f, 0.0, 0.0);
            if !why.is_empty() {
                self.changed(&s.name, why);
            }
            return id;
        }
        if MAILS.contains(&t) {
            let pick = |a: &str, b: &str| text(some(js::at(p, &["filters", a])).or(js::at(p, &["filters", b])));
            let mut f = Map::new();
            for (k, v) in [("from", pick("sender", "from")), ("subject", pick("q", "subject"))] {
                if !v.is_empty() && !v.starts_with('=') {
                    f.insert(k.into(), json!(v));
                }
            }
            self.changed(&s.name, "It now looks at the email account set in Settings, every 5 minutes. The mail lock applies.");
            return self.add(s, "trigger.mail", Value::Object(f), 0.0, 0.0);
        }
        if t == "localFileTrigger" {
            let path = text(p.get("path"));
            let mut f = json!({ "folder": path });
            if is(p.get("triggerOn"), "file") {
                if let Some(i) = path.rfind(['\\', '/']) {
                    f["folder"] = json!(path[..i]);
                    if i + 1 < path.len() {
                        f["pattern"] = json!(path[i + 1..]);
                    }
                }
            }
            if some(p.get("events")).is_some_and(|e| !compact(e).contains("add")) {
                self.changed(&s.name, "Routines only start for new files, not changed or deleted ones.");
            }
            return self.add(s, "trigger.file", f, 0.0, 0.0);
        }
        if t == "rssFeedReadTrigger" && text(p.get("feedUrl")).starts_with("http") {
            self.changed(&s.name, "It now starts when the feed's page changes (checked every few hours).");
            return self.add(s, "trigger.page", json!({ "url": text(p.get("feedUrl")), "find": "", "hours": 6 }), 0.0, 0.0);
        }
        if !["manualTrigger", "start"].contains(&t) {
            let how = match t {
                "webhook" => "a web call".to_string(),
                "formTrigger" => "a web form".into(),
                "chatTrigger" => "a chat message".into(),
                "executeWorkflowTrigger" => "another workflow".into(),
                "errorTrigger" => "another workflow failing".into(),
                t => service_words(t.strip_suffix("Trigger").unwrap_or(t)),
            };
            let chat = if t == "chatTrigger" { " (To chat with a model, use Chat: routines are for jobs that run by themselves.)" } else { "" };
            self.changed(&s.name, format!("In n8n it started from {how}. Routines can't listen for that, so it starts when you press Run now. Change the start step if you like.{chat}"));
        }
        self.add(s, "trigger.manual", json!({}), 0.0, 0.0)
    }

    fn one(&mut self, s: &Step, kind: &str, f: Value) -> Mapped {
        let id = self.add(s, kind, f, 0.0, 0.0);
        let out = self.node(&id).map(exec_outs).and_then(|l| l.into_iter().next()).unwrap_or_else(|| "then".into());
        Mapped::new(&id, vec![vec![(id.clone(), out)]], Some(&id))
    }
    fn needs(&mut self, s: &Step, why: impl Into<String>) -> Mapped {
        let why = why.into();
        let id = self.add(s, "todo", json!({ "was": js::slice(&format!("{} ({})", s.name, service_words(&s.kind)), 200), "why": js::slice(&why, 400) }), 0.0, 0.0);
        Mapped { todo: format!("Needs replacing: {why}."), ..Mapped::new(&id, vec![vec![exit(&id, "then")]], Some(&id)) }
    }
    /// The ways out of a step that can fail: then, and failed where n8n had a wire for errors.
    fn or_failed(s: &Step, id: &str) -> Vec<Vec<Exit>> {
        let mut e = vec![vec![exit(id, "then")]];
        if s.on_error == "continueErrorOutput" {
            e.push(vec![exit(id, "failed")]);
        }
        e
    }
    fn tool(&mut self, s: &Step, name: &str, vals: Vec<(&'static str, Option<Value>)>) -> Mapped {
        let id = self.add(s, "tool", json!({ "tool": name }), 0.0, 0.0);
        Mapped { fill: Fill::Tool(id.clone(), vals), ..Mapped::new(&id, Self::or_failed(s, &id), Some(&id)) }
    }

    fn convert(&mut self, s: &Step) -> Mapped {
        let (p, t) = (&s.p, s.kind.as_str());
        let op = |other: &str| some(p.get("operation")).map_or(other.to_string(), |o| js::string(Some(o)));
        if let Some(why) = pass_why(t) {
            return Mapped::pass(why);
        }
        if t == "splitOut" || t == "splitInBatches" || (t == "itemLists" && is(p.get("operation"), "splitOutItems")) {
            // n8n runs the next steps once per item; For each does the same over the lines of the text before it.
            let lines = self.add(s, "lines", json!({ "text": "" }), -40.0, 0.0);
            let each = self.add(s, "forEach", json!({ "list": format!("{{{{{lines}.list}}}}") }), 230.0, 0.0);
            self.link(&lines, "then", &each);
            self.changed(&s.name, "n8n split the data into items. Here the text is split into lines and the next steps repeat for each line. Check it splits the way you want.");
            let exits = if t == "splitInBatches" && s.v >= 3.0 { vec![vec![exit(&each, "done")], vec![exit(&each, "each")]] } else { vec![vec![exit(&each, "each")]] };
            return Mapped { fill: Fill::Lines(lines.clone()), ..Mapped::new(&lines, exits, Some(&each)) };
        }
        if t == "set" || t == "editFields" {
            // One Text step per field, in a row, so later steps can use each field by name.
            let mut pairs = set_pairs(p);
            pairs.truncate(12);
            if pairs.is_empty() {
                return Mapped::pass("");
            }
            let ids: Vec<String> = (0..pairs.len()).map(|i| self.add(s, "text", json!({ "text": "" }), 0.0, i as f64 * 110.0)).collect();
            for (i, id) in ids.iter().enumerate() {
                let note = js::slice(&format!("{}: {}", s.name, pairs[i].0), 300);
                if let Some(n) = self.nodes.iter_mut().find(|n| n["id"] == id.as_str()) {
                    n["note"] = json!(note);
                }
                if let Some(next) = ids.get(i + 1) {
                    self.link(id, "then", next);
                }
            }
            if pairs.len() > 1 {
                self.changed(&s.name, format!("Its {0} fields became {0} Text steps in a row.", pairs.len()));
            }
            let last = ids.last().cloned().unwrap_or_default();
            let fields = pairs.iter().zip(&ids).map(|((k, _), id)| (k.clone(), id.clone())).collect();
            let keep_rest = !is(p.get("include"), "none") && js::not_false(p.get("includeOtherFields"));
            let fill = Fill::Texts(ids.iter().cloned().zip(pairs.into_iter().map(|x| x.1)).collect());
            return Mapped { fields: Some(fields), keep_rest, fill, ..Mapped::new(&ids[0], vec![vec![exit(&last, "then")]], Some(&last)) };
        }
        if t == "if" || t == "filter" {
            return self.if_steps(s, t == "filter");
        }
        if t == "switch" {
            return self.switch_steps(s);
        }
        if t == "wait" {
            if some(p.get("resume")).is_some_and(|r| !is(Some(r), "timeInterval")) {
                return self.needs(s, "it waited for a web call, a form or a set date; a routine only waits a number of seconds");
            }
            let unit = match some(p.get("unit")).map(|u| js::string(Some(u))).as_deref().unwrap_or(if s.v >= 1.1 { "seconds" } else { "hours" }) {
                "minutes" => 60.0,
                "hours" => 3600.0,
                "days" => 86400.0,
                _ => 1.0,
            };
            let secs = js::round(nn(p.get("amount")).map_or(1.0, |a| num_or(Some(a), 0.0)) * unit);
            if secs > tables()["limits"]["waitS"].as_f64().unwrap_or(3600.0) {
                let long = if secs >= 86400.0 { format!("{} days", js::num_text(js::round(secs / 86400.0))) } else { format!("{} hours", js::num_text(js::round(secs / 3600.0))) };
                return self.needs(s, format!("it waited {long}; a routine waits up to an hour. Split it into two routines with a Schedule start instead"));
            }
            return self.one(s, "wait", json!({ "seconds": js::num(secs) }));
        }
        if t == "stopAndError" {
            let m = self.one(s, "stop", json!({ "failed": true, "why": "" }));
            let why = some(p.get("errorMessage")).or(some(p.get("errorDescription"))).cloned().unwrap_or(json!("Stopped."));
            let id = m.entry.clone().unwrap_or_default();
            return Mapped { fill: Fill::Stop(id, Some(why)), ..m };
        }
        if t == "httpRequest" {
            let method = some(p.get("method")).or(some(p.get("requestMethod"))).map_or("GET".into(), |m| js::string(Some(m)).to_uppercase());
            if method != "GET" {
                return self.needs(s, format!("it sent data to a web service ({method}); routines only read pages"));
            }
            let mut url = text(p.get("url"));
            let q: Vec<String> = list(some(js::at(p, &["queryParameters", "parameters"])).or(js::at(p, &["queryParametersUi", "parameter"])))
                .into_iter()
                .flatten()
                .filter(|x| truthy(x.get("name")))
                .map(|x| format!("{}={}", js::string(x.get("name")), nn(x.get("value")).map(|v| js::string(Some(v))).unwrap_or_default()))
                .collect();
            if !q.is_empty() && js::not_false(p.get("sendQuery")) {
                url = format!("{url}{}{}", if url.contains('?') { "&" } else { "?" }, q.join("&"));
            }
            if some(p.get("authentication")).is_some_and(|a| !is(Some(a), "none")) || truthy(p.get("sendHeaders")) {
                self.changed(&s.name, "It signed in or sent headers in n8n. Here the page is read without them, so a page that needs a key won't work.");
            }
            return self.tool(s, "fetch_page", vec![("url", Some(json!(url)))]);
        }
        if t == "rssFeedRead" {
            return self.tool(s, "fetch_page", vec![("url", p.get("url").cloned())]);
        }
        if ["readWriteFile", "readBinaryFile", "readBinaryFiles", "writeBinaryFile"].contains(&t) {
            if t == "writeBinaryFile" || is(p.get("operation"), "write") {
                self.changed(&s.name, "It wrote the data from the step before into the file.");
                return self.tool(s, "write_file", vec![("path", p.get("fileName").cloned()), ("content", Some(json!("={{ $json.text }}")))]);
            }
            let path = nn(p.get("fileSelector")).or(p.get("filePath")).cloned();
            if text(path.as_ref()).contains(['*', '?']) {
                return self.needs(s, "it read many files at once with * in the name; use \"List a folder\" and For each");
            }
            return self.tool(s, "read_file", vec![("path", path)]);
        }
        if ["gmail", "microsoftOutlook", "emailReadImap"].contains(&t) {
            let o = op("getAll");
            let low = o.to_lowercase();
            let writes = ["send", "reply", "draft", "delete", "add", "remove", "mark", "create", "update"].iter().any(|w| low.contains(w));
            if writes || !truthy(p.get("operation")) {
                return self.needs(s, "it sent or changed email; routines only read email");
            }
            self.changed(&s.name, "It reads the email account set in Settings.");
            if o == "get" {
                return self.tool(s, "read_email", vec![("action", Some(json!("read"))), ("id", p.get("messageId").cloned())]);
            }
            return self.tool(s, "read_email", vec![("action", Some(json!("list"))), ("days", Some(json!(1))), ("from", some(js::at(p, &["filters", "sender"])).cloned())]);
        }
        if t == "emailSend" || t == "sendEmail" {
            return self.needs(s, "it sent email; routines don't send email. Use \"Send notification\" to tell yourself");
        }
        if t == "executeCommand" || t == "ssh" {
            return self.needs(s, "it ran a command; routines never run commands");
        }
        if ["code", "function", "functionItem", "aiTransform"].contains(&t) {
            return self.needs(s, "it ran code; code from an import never runs. Rebuild it with Text, If and For each");
        }
        if t == "executeWorkflow" || t == "toolWorkflow" {
            return self.needs(s, "it ran another n8n workflow; import that one too and run it from here");
        }
        if t == "dateTime" && !truthy(p.get("value")) {
            let o = op("getCurrentDate").to_lowercase();
            if o.contains("format") || o.contains("current") {
                self.changed(&s.name, "It now uses the time the routine started.");
                return Mapped { from_start: true, ..Mapped::pass("") };
            }
        }
        if AI_STEPS.contains(&t) {
            return self.ai_step(s);
        }
        if ai_part(t) {
            return self.needs(s, "it was part of an AI step that \"Ask the model\" covers differently");
        }
        // A notifier that only tells you something: a routine can tell you too, but it can't reach the service.
        if ["telegram", "slack", "discord", "mattermost", "matrix", "pushover", "pushbullet", "pushcut", "gotify", "ntfy", "whatsApp", "twilio", "microsoftTeams", "signal"].iter().any(|n| t.starts_with(n)) {
            return self.needs(s, format!("it sent a message on {}. Routines can't reach that; to tell yourself, use \"Send notification\" or \"Post in Routines chat\"", service_words(t)));
        }
        self.needs(s, format!("{} is a service or n8n step that isn't available here", service_words(t)))
    }

    fn if_steps(&mut self, s: &Step, filter: bool) -> Mapped {
        let p = &s.p;
        let conds = conditions(p);
        if conds.is_empty() {
            return self.needs(s, "its test couldn't be read");
        }
        let any = some(js::at(p, &["conditions", "combinator"])).or(some(p.get("combineOperation"))).is_some_and(|c| js::string(Some(c)).to_lowercase().contains("or"));
        let ids: Vec<String> = (0..conds.len()).map(|i| self.add(s, "if", json!({}), 0.0, i as f64 * 150.0)).collect();
        let (mut yes, mut no) = (Vec::new(), Vec::new());
        for (i, c) in conds.iter().enumerate() {
            let (pass, fail) = if c.flip { ("no", "yes") } else { ("yes", "no") };
            // And: every test must pass, so a pass goes on to the next test. Or: any pass is enough.
            let (ends, end, goes, list) = if any { (&mut yes, pass, fail, &mut no) } else { (&mut no, fail, pass, &mut yes) };
            ends.push(exit(&ids[i], end));
            match ids.get(i + 1) {
                Some(next) => self.wires.push(Wire { from: ids[i].clone(), out: goes.into(), to: next.clone() }),
                None => list.push(exit(&ids[i], goes)),
            }
            if !c.why.is_empty() {
                self.changed(&s.name, c.why.clone());
            }
        }
        if conds.len() > 1 {
            self.changed(&s.name, format!("Its {0} tests became {0} If steps in a row.", conds.len()));
        }
        if filter {
            self.changed(&s.name, "A filter in n8n drops what doesn't pass; here the run just stops there.");
        }
        let exits = if filter { vec![yes] } else { vec![yes, no] };
        Mapped { fill: Fill::Ifs(ids.iter().cloned().zip(conds).collect()), ..Mapped::new(&ids[0], exits, None) }
    }

    fn switch_steps(&mut self, s: &Step) -> Mapped {
        let p = &s.p;
        let rules = switch_rules(p);
        if rules.is_empty() {
            return self.needs(s, "its rules couldn't be read");
        }
        let ids: Vec<String> = (0..rules.len()).map(|i| self.add(s, "if", json!({}), 0.0, i as f64 * 150.0)).collect();
        let mut exits: Vec<Vec<Exit>> = Vec::new();
        let grow = |e: &mut Vec<Vec<Exit>>, i: usize| {
            if e.len() <= i {
                e.resize(i + 1, Vec::new());
            }
        };
        for (i, c) in rules.iter().enumerate() {
            let (pass, fail) = if c.flip { ("no", "yes") } else { ("yes", "no") };
            grow(&mut exits, c.out);
            exits[c.out].push(exit(&ids[i], pass));
            if let Some(next) = ids.get(i + 1) {
                self.link(&ids[i], fail, next);
            } else if is(js::at(p, &["options", "fallbackOutput"]), "extra") || p.get("fallbackOutput").is_some() {
                grow(&mut exits, rules.len());
                exits[rules.len()] = vec![exit(&ids[i], fail)];
            }
            if !c.why.is_empty() {
                self.changed(&s.name, c.why.clone());
            }
        }
        self.changed(&s.name, format!("Its {} ways became If steps in a row: the first test that passes wins.", rules.len()));
        Mapped { fill: Fill::Ifs(ids.iter().cloned().zip(rules).collect()), ..Mapped::new(&ids[0], exits, None) }
    }

    fn ai_step(&mut self, s: &Step) -> Mapped {
        let (p, t) = (&s.p, s.kind.as_str());
        if ["openAi", "anthropic", "googleGemini"].contains(&t) {
            if let Some(r) = some(p.get("resource")).filter(|r| !is(Some(r), "text") && !is(Some(r), "chat")) {
                let what = if is(Some(r), "image") { "pictures" } else if is(Some(r), "audio") { "sound" } else { "files" };
                return self.needs(s, format!("it made or read {what} with AI; \"Ask the model\" only works with words"));
            }
        }
        if t == "chainRetrievalQa" {
            return self.needs(s, "it looked things up in a vector store; use \"Search files\" before an \"Ask the model\" step");
        }
        // Several messages become one question; any formula in them stays a formula.
        let join = |l: Vec<Option<&Value>>| -> String {
            let parts: Vec<String> = l.into_iter().map(text).filter(|x| !x.is_empty()).collect();
            if parts.iter().any(|x| x.starts_with('=')) {
                format!("={}", parts.iter().map(|x| x.strip_prefix('=').unwrap_or(x)).collect::<Vec<_>>().join("\n\n"))
            } else {
                parts.join("\n\n")
            }
        };
        let mut sys = some(js::at(p, &["options", "systemMessage"])).or(some(p.get("systemMessage"))).cloned();
        let mut prompt = String::new();
        if let Some(l) = list(js::at(p, &["messages", "values"])) {
            prompt = join(l.iter().map(|x| nn(x.get("content")).or(x.get("message"))).collect());
        } else if let Some(l) = list(js::at(p, &["messages", "messageValues"])) {
            prompt = join(l.iter().map(|x| x.get("message")).collect());
        }
        if let Some(l) = list(js::at(p, &["prompt", "messages"])) {
            prompt = join(l.iter().map(|x| x.get("content")).collect());
        }
        // With its own prompt text, the messages are the instructions around it (n8n's chain); without, they're the prompt.
        let own = text(some(p.get("text")).or(some(p.get("prompt")).filter(|x| x.is_string())).or(p.get("inputText")));
        if !own.is_empty() && !prompt.is_empty() && sys.is_none() {
            sys = Some(json!(prompt));
        }
        if !own.is_empty() {
            prompt = own;
        }
        // An agent or chain without its own prompt reads the chat message that started it.
        if prompt.is_empty() && ["agent", "chainLlm"].contains(&t) && !is(p.get("promptType"), "define") {
            prompt = "={{ $json.chatInput }}".into();
        }
        let prompt = (!prompt.is_empty()).then(|| json!(prompt));
        if let Some(tools) = self.ai_tools.get(&s.name).cloned() {
            let many = if tools.len() > 1 { "s" } else { "" };
            self.changed(&s.name, format!("It could use {} tool{many} ({}). \"Ask the model\" only answers, so put tool steps before it.", tools.len(), tools.iter().take(4).cloned().collect::<Vec<_>>().join(", ")));
        }
        self.changed(&s.name, "It asks the small local model instead of an online AI.");
        if t == "textClassifier" {
            let groups: Vec<String> = list(js::at(p, &["categories", "categories"])).into_iter().flatten().map(|c| text(c.get("category"))).filter(|c| !c.is_empty()).collect();
            if groups.is_empty() {
                return self.needs(s, "its sorting groups couldn't be read");
            }
            let id = self.add(s, "brain", json!({}), 0.0, 0.0);
            let ifs: Vec<String> = groups.iter().enumerate().map(|(i, c)| self.add(s, "if", json!({ "value": format!("{{{{{id}.answer}}}}"), "test": "contains", "with": c }), 300.0, i as f64 * 150.0)).collect();
            self.link(&id, "then", &ifs[0]);
            for w in ifs.windows(2) {
                self.link(&w[0], "no", &w[1]);
            }
            return Mapped { fill: Fill::Sort { id: id.clone(), groups, prompt }, ..Mapped::new(&id, ifs.iter().map(|i| vec![exit(i, "yes")]).collect(), Some(&id)) };
        }
        let id = self.add(s, "brain", json!({}), 0.0, 0.0);
        let question = match t {
            "chainSummarization" => "Sum this up in a few lines.".to_string(),
            "sentimentAnalysis" => "Is the feeling in this good? Answer yes or no.".into(),
            "informationExtractor" => {
                let names: Vec<String> = list(js::at(p, &["attributes", "attributes"])).into_iter().flatten().filter(|a| truthy(a.get("name"))).map(|a| js::string(a.get("name"))).collect();
                format!("Pull these out of it, one per line as \"name: value\": {}.", if names.is_empty() { "the main facts".into() } else { names.join(", ") })
            }
            _ => String::new(),
        };
        Mapped { fill: Fill::Brain { id: id.clone(), kind: s.kind.clone(), question, sys, prompt }, ..Mapped::new(&id, Self::or_failed(s, &id), Some(&id)) }
    }

    // ---- Formulas: n8n's ={{ $json.x }} and $('Step').item.json.x become {{step.pin}} ----

    fn ref_of(&self, name: &str, field: &str) -> Option<Exit> {
        self.ref_past(name, field, &mut HashSet::new())
    }
    /// `seen`: the steps already asked (each is asked once, so steps that go round or meet again end).
    fn ref_past(&self, name: &str, field: &str, seen: &mut HashSet<String>) -> Option<Exit> {
        let m = self.map.get(name)?;
        if !seen.insert(name.to_string()) {
            return None;
        }
        // A left-out step (or an If) passes on the data of the steps before it: the first of them that has this field.
        let mut before = || self.parents.get(name).into_iter().flatten().find_map(|up| self.ref_past(up, field, seen));
        if m.pass {
            if m.from_start {
                let n = self.node(&self.trig)?;
                let pin = if outs_of(n).contains_key("at") { "at".into() } else { pin_for(n, field)? };
                return Some((self.trig.clone(), pin));
            }
            return before();
        }
        let Some(at) = &m.at else { return before() };
        // A Set step: each field has its own step; a field it didn't set comes from the step before it.
        if let Some(f) = &m.fields {
            if let Some((_, id)) = f.iter().rev().find(|(k, _)| k == field) {
                return Some(exit(id, "text"));
            }
            if !field.is_empty() && m.keep_rest {
                return self.parents.get(name).and_then(|l| l.first()).and_then(|up| self.ref_past(up, field, seen));
            }
        }
        pin_for(self.node(at)?, field).map(|pin| (at.clone(), pin))
    }

    fn prev_text(&self, s: &Step) -> String {
        self.parents.get(&s.name).and_then(|l| l.first()).and_then(|up| self.ref_of(up, "text")).map(wire_text).unwrap_or_default()
    }

    /// chunk: one formula's JavaScript as a value, or marked for a person to rewrite.
    fn chunk(&self, code: &str, s: &Step) -> String {
        // Turning a value into words changes nothing here (values are already words).
        let mut c = js::trim(code).to_string();
        for _ in 0..3 {
            let mut x = c.as_str();
            if let Some(y) = x.strip_prefix("JSON.stringify(").and_then(|y| y.strip_suffix(')')) {
                x = y;
            }
            if let Some(y) = [".toString()", ".trim()", ".toJsonString()"].iter().find_map(|e| x.strip_suffix(e)) {
                x = y;
            }
            c = js::trim(x).to_string();
        }
        let group = |m: &[Option<(usize, String)>], i: usize| m.get(i).cloned().flatten().map(|x| x.1).unwrap_or_default();
        if let Some(m) = jsre::first(&json_pick(), "", &c) {
            let up = self.parents.get(&s.name).and_then(|l| l.first());
            if let Some(r) = up.and_then(|up| self.ref_of(up, &first_key(&group(&m, 1)))) {
                return wire_text(r);
            }
        }
        if let Some(m) = jsre::first(&node_pick(), "", &c) {
            let name = [2, 4, 6].iter().map(|i| group(&m, *i)).find(|x| !x.is_empty()).unwrap_or_default();
            if let Some(r) = self.ref_of(&name, &first_key(&group(&m, 7))) {
                return wire_text(r);
            }
        }
        if ["$now", "$today", "new Date()"].iter().any(|x| c.starts_with(x)) && self.node(&self.trig).is_some_and(|n| outs_of(n).contains_key("at")) {
            return format!("{{{{{}.at}}}}", self.trig);
        }
        if c.len() > 1 && (c.starts_with('"') && c.ends_with('"') || c.starts_with('\'') && c.ends_with('\'')) {
            let inner = &c[1..c.len() - 1];
            if !inner.contains(['"', '\'']) {
                return inner.to_string();
            }
        }
        if jsre::test(r"^(true|false|-?\d+(\.\d+)?)$", "", &c) {
            return c;
        }
        format!("[[n8n: {}]]", js::slice(&c, 300))
    }

    fn expr(&self, v: Option<&Value>, s: &Step) -> String {
        let t = text(v);
        let Some(f) = t.strip_prefix('=') else { return t };
        let mut out = String::new();
        let mut rest = f;
        while let Some(a) = rest.find("{{") {
            let Some(b) = rest[a + 2..].find("}}") else { break };
            out.push_str(&rest[..a]);
            out.push_str(&self.chunk(&rest[a + 2..a + 2 + b], s));
            rest = &rest[a + 2 + b + 2..];
        }
        out + rest
    }

    /// Formulas are turned into values now that every step has its id.
    fn fill(&mut self, s: &Step, fill: Fill) {
        match fill {
            Fill::None => {}
            Fill::Texts(l) => {
                for (id, v) in l {
                    let t = self.expr(v.as_ref(), s);
                    self.set(&id, "text", json!(t));
                }
            }
            Fill::Ifs(l) => {
                for (id, c) in l {
                    let v = self.expr(c.value.as_ref(), s);
                    self.set(&id, "value", json!(v));
                    self.set(&id, "test", json!(c.test));
                    if let Some(w) = &c.with {
                        let w = self.expr(Some(w), s);
                        self.set(&id, "with", json!(w));
                    }
                }
            }
            Fill::Stop(id, why) => {
                let t = self.expr(why.as_ref(), s);
                self.set(&id, "why", json!(t));
            }
            Fill::Tool(id, vals) => {
                let numbers = |k: &str| self.node(&id).and_then(|n| tool_def(n.pointer("/f/tool"))).is_some_and(|t| t["fields"][k] == "number");
                let mut done = Vec::new();
                for (k, v) in vals {
                    let v = match nn(v.as_ref()) {
                        None => continue,
                        Some(Value::String(t)) if t.is_empty() => continue,
                        Some(n @ Value::Number(_)) => n.clone(),
                        v => json!(self.expr(v, s)),
                    };
                    let whole = v.as_str().is_some_and(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()));
                    done.push((k, if k == "days" && whole && numbers(k) { js::num(js::number(Some(&v))) } else { v }));
                }
                for (k, v) in done {
                    self.set(&id, k, v);
                }
            }
            Fill::Brain { id, kind, question, sys, prompt } => {
                let ask = prompt.as_ref().map(|p| self.expr(Some(p), s));
                let told = sys.as_ref().map(|x| self.expr(Some(x), s)).unwrap_or_default();
                let input = if question.is_empty() && sys.is_none() { String::new() } else { ask.clone().unwrap_or_else(|| self.prev_text(s)) };
                let q = if !question.is_empty() { question } else if !told.is_empty() { told } else { ask.unwrap_or_else(|| "Answer this.".into()) };
                self.set(&id, "question", json!(js::slice(&q, 3800)));
                self.set(&id, "input", json!(input));
                self.set(&id, "answer", json!(if kind == "sentimentAnalysis" { "yesno" } else { "text" }));
            }
            Fill::Sort { id, groups, prompt } => {
                let input = prompt.as_ref().map_or_else(|| self.prev_text(s), |p| self.expr(Some(p), s));
                self.set(&id, "question", json!(format!("Which one of these fits best: {}? Answer with just its name.", groups.join(", "))));
                self.set(&id, "input", json!(input));
                self.set(&id, "answer", json!("text"));
            }
            Fill::Lines(id) => {
                let t = self.prev_text(s);
                self.set(&id, "text", json!(t));
            }
        }
    }

    // ---- Wires ----

    /// Where an n8n step's input goes: its first step, or (for a left-out one) the steps after it.
    fn entries(&self, name: &str, seen: &mut HashSet<String>) -> Vec<String> {
        if !seen.insert(name.to_string()) {
            return Vec::new();
        }
        let Some(m) = self.map.get(name) else { return Vec::new() };
        match &m.entry {
            Some(e) => vec![e.clone()],
            None => self.outs_of(name).first().into_iter().flatten().flat_map(|x| self.entries(x, seen)).collect(),
        }
    }

    /// Wires that go back to an earlier step (n8n's loops). For each repeats by itself; any other loop is said.
    fn back_edges(&mut self, name: &str, state: &mut HashMap<String, u8>, back: &mut HashSet<(String, String)>) {
        state.insert(name.into(), 1);
        for x in self.outs_of(name).iter().flatten().cloned().collect::<Vec<_>>() {
            match state.get(&x) {
                Some(1) => {
                    back.insert((name.into(), x.clone()));
                    if !self.step(&x).is_some_and(|s| s.kind == "splitInBatches" || s.kind == "splitOut") {
                        self.changed(&x, WENT_BACK);
                    }
                }
                Some(_) => {}
                None => self.back_edges(&x, state, back),
            }
        }
        state.insert(name.into(), 2);
    }

    fn wire(&mut self, from: &str, out: &str, to: &str) -> bool {
        if from == to || !self.used.insert(exit(from, out)) {
            return false;
        }
        self.link(from, out, to);
        true
    }
    fn after(&self, id: &str) -> HashSet<String> {
        let mut seen = HashSet::new();
        let mut stack = vec![id.to_string()];
        while let Some(x) = stack.pop() {
            if seen.contains(&x) {
                continue;
            }
            stack.extend(self.wires.iter().filter(|w| w.from == x).map(|w| w.to.clone()));
            seen.insert(x);
        }
        seen
    }
    /// The end of the row that starts at `start`: the step and its free pin, or (true) the pin that leads to a place
    /// where rows meet.
    fn tail_of(&self, start: Option<&str>, joins: &HashSet<String>) -> Option<(String, &'static str, bool)> {
        let mut id = start?.to_string();
        let mut seen = HashSet::new();
        for _ in 0..400 {
            if !seen.insert(id.clone()) {
                return None;
            }
            let n = self.node(&id)?;
            let pins = exec_outs(n);
            let out = if n["kind"] == "forEach" {
                "done"
            } else if pins.len() == 1 || pins.first().is_some_and(|p| p == "then") {
                "then"
            } else {
                return None;
            };
            match self.wires.iter().find(|w| w.from == id && w.out == out) {
                None => return Some((id, out, false)),
                Some(w) if joins.contains(&w.to) => return Some((id, out, true)),
                Some(w) => id = w.to.clone(),
            }
        }
        None
    }

    /// A step that went to several places at once in n8n: here they run one after the other.
    fn in_a_row(&mut self, fanouts: Vec<(Exit, Vec<String>, String)>) {
        let mut count: HashMap<&str, usize> = HashMap::new();
        for w in &self.wires {
            *count.entry(&w.to).or_default() += 1;
        }
        let joins: HashSet<String> = count.into_iter().filter(|(_, c)| *c > 1).map(|(k, _)| k.to_string()).collect();
        let mut done = HashSet::new();
        for (src, rest, name) in fanouts {
            if !done.insert(src.clone()) {
                continue;
            }
            let at = |me: &Self| me.wires.iter().position(|w| w.from == src.0 && w.out == src.1);
            let mut first = at(self).map(|i| self.wires[i].to.clone());
            let mut ok = true;
            for next in rest {
                if self.after(&src.0).contains(&next) {
                    continue; // it already runs later in the row
                }
                // Both ways meet again at the first one (an n8n Merge): this way runs first, and leads on to there.
                if let Some(f) = &first {
                    if self.after(&next).contains(f) && !self.after(f).contains(&next) {
                        if let Some(i) = at(self) {
                            self.wires[i].to = next.clone();
                            first = Some(next);
                            continue;
                        }
                    }
                }
                let Some((id, out, join)) = self.tail_of(first.as_deref(), &joins).filter(|t| !self.after(&next).contains(&t.0)) else {
                    ok = false;
                    break;
                };
                if join {
                    self.wires.retain(|w| !(w.from == id && w.out == out));
                    self.used.remove(&exit(&id, out));
                }
                self.wire(&id, out, &next);
                first = Some(next);
            }
            self.changed(&name, if ok { "It went to several steps at once in n8n; here they run one after the other." } else { "It went to several steps at once in n8n. They couldn't all be put in a row, so wire the rest yourself (they have red marks)." });
        }
    }

    fn loops_back(&self, id: &str, state: &mut HashMap<String, u8>, back: &mut Vec<(String, String, String)>) {
        state.insert(id.into(), 1);
        for w in self.wires.iter().filter(|w| w.from == id) {
            match state.get(&w.to) {
                Some(1) => back.push((w.from.clone(), w.out.clone(), w.to.clone())),
                Some(_) => {}
                None => self.loops_back(&w.to, state, back),
            }
        }
        state.insert(id.into(), 2);
    }
}

const WENT_BACK: &str = "n8n went back to this step to repeat it. Routines repeat only with For each, so that wire was left out.";

fn wire_text((id, pin): Exit) -> String {
    format!("{{{{{id}.{pin}}}}}")
}

/// pinFor: the pin that stands for an n8n field: the same name, a known other name for it, or (for a step with one
/// value, like a For each item or a whole page) that value. A field with no match stays a formula to fix.
fn pin_for(n: &Value, field: &str) -> Option<String> {
    let o = outs_of(n);
    let f = field.to_lowercase();
    if !f.is_empty() && o.contains_key(&f) {
        return Some(f);
    }
    let alias = match f.as_str() {
        "textplain" | "texthtml" | "snippet" | "body" | "html" | "content" | "data" => "text",
        "output" | "response" | "message" | "choices" => "answer",
        "sender" => "from",
        "filepath" => "path",
        "filename" => "name",
        _ => "",
    };
    if o.contains_key(alias) {
        return Some(alias.into());
    }
    if f == "text" && o.contains_key("answer") {
        return Some("answer".into());
    }
    if n["kind"] == "todo" {
        return Some("text".into());
    }
    if f.is_empty() || n["kind"] == "forEach" {
        return ["item", "answer", "text", "list", "path", "at"].iter().find(|p| o.contains_key(**p)).map(|p| p.to_string());
    }
    None
}

const PATH: &str = r#"(?:\??\.([A-Za-z_$][\w$]*)|\??\.?\[\s*["']([^"'\]]+)["']\s*\]|\??\.?\[\s*\d+\s*\])"#;

fn json_pick() -> String {
    format!(r"^(?:\$json|\$input\s*\.\s*(?:item|first\(\)|last\(\)|all\(\)\[0\])\s*\.\s*json)((?:{PATH})*)\s*$")
}
fn node_pick() -> String {
    let item = r"(?:item|first\(\)|last\(\)|all\(\)\[0\]|itemMatching\([^)]*\))";
    format!(r#"^(?:\$\(\s*(["'])(.+?)\1\s*\)\s*\.\s*{item}|(?:\$item\(\s*\d+\s*\)\s*\.\s*)?\$node\s*\[\s*(["'])(.+?)\3\s*\]|\$items\(\s*(["'])(.+?)\5\s*\)\s*\[0\])\s*\.\s*json((?:{PATH})*)\s*$"#)
}
/// firstKey: the first named key of a path (.a.b, ["a"], [0].a).
fn first_key(tail: &str) -> String {
    jsre::all(PATH, "g", tail).into_iter().find_map(|m| m.into_iter().skip(1).flatten().map(|x| x.1).find(|x| !x.is_empty())).unwrap_or_default()
}

/// importN8n: a workflow (already read from its JSON, js::normalize'd) as a routine called `id`, and the report: { name,
/// steps, kept, changed, todo, dropped: [{ step, text }], starts, start, lines }. `start` picks one of several starts;
/// `now` is the day, for the routine's description.
pub fn import(raw: &Value, id: &str, start: &str, now: &str) -> Result<(Value, Value), String> {
    let mut wf = raw;
    if wf.is_object() && !wf["nodes"].is_array() {
        if let Some(inner) = wf.get("workflow").filter(|w| w.is_object()) {
            wf = inner;
        }
    }
    let Some(all) = list(wf.get("nodes")) else { return Err("That isn't an n8n workflow (it has no \"nodes\").".into()) };
    let name = js::slice(&some(wf.get("name")).map_or_else(|| "Imported routine".into(), |n| js::string(Some(n))), 80);

    // n8n steps by name (names are how n8n's wires and formulas point at steps).
    let mut steps: Vec<Rc<Step>> = Vec::new();
    let mut index = HashMap::new();
    for n in all {
        let Some(nm) = n.get("name").and_then(Value::as_str) else { continue };
        if index.contains_key(nm) {
            continue;
        }
        let kind = js::string_or_empty(n.get("type"));
        let kind = ["@n8n/n8n-nodes-langchain.", "n8n-nodes-base."].iter().find_map(|p| kind.strip_prefix(p)).unwrap_or(&kind).to_string();
        let pos = list(n.get("position"));
        let xy = |i: usize| num_or(pos.and_then(|p| p.get(i)), 0.0);
        let on_error = some(n.get("onError")).map(|e| js::string(Some(e))).unwrap_or_default();
        index.insert(nm.to_string(), steps.len());
        steps.push(Rc::new(Step { name: nm.into(), kind, v: num_or(n.get("typeVersion"), 1.0), p: n.get("parameters").filter(|p| p.is_object()).cloned().unwrap_or_else(|| json!({})), x: xy(0), y: xy(1), off: js::is_true(n.get("disabled")), on_error }));
    }
    let max = tables()["limits"]["nodes"].as_u64().unwrap_or(120) as usize;
    let too_many = || format!("That workflow has more steps than a routine can hold ({max}).");
    if steps.len() > max * 8 {
        return Err(too_many());
    }
    // Main wires: name -> [output index] -> [names]. Parents: name -> [names] (for $json, "the step before").
    let conns = js::spread(wf.get("connections").filter(|c| c.is_object()));
    let mut outs: Vec<(String, Vec<Vec<String>>)> = Vec::new();
    let mut parents: HashMap<String, Vec<String>> = HashMap::new();
    let mut in_main: Vec<String> = Vec::new();
    let mut ai_tools: HashMap<String, Vec<String>> = HashMap::new();
    let mut seen_main = HashSet::new();
    let mut wired = |n: &str| {
        if seen_main.insert(n.to_string()) {
            in_main.push(n.to_string());
        }
    };
    for (from, c) in &conns {
        for x in list(c.get("ai_tool")).into_iter().flatten().flat_map(|a| a.as_array().cloned().unwrap_or_else(|| vec![a.clone()])) {
            if let Some(to) = some(x.get("node")) {
                ai_tools.entry(js::string(Some(to))).or_default().push(from.clone());
            }
        }
        let (true, Some(main)) = (index.contains_key(from), list(c.get("main"))) else { continue };
        let l: Vec<Vec<String>> = main.iter().map(|a| list(Some(a)).into_iter().flatten().filter_map(|x| x.get("node").and_then(Value::as_str)).filter(|x| index.contains_key(*x) && *x != from).map(String::from).collect()).collect();
        wired(from);
        for to in l.iter().flatten() {
            wired(to);
            let up = parents.entry(to.clone()).or_default();
            if !up.contains(from) {
                up.push(from.clone());
            }
        }
        outs.push((from.clone(), l));
    }
    let min = steps.iter().fold((0.0f64, 0.0f64), |m, s| (m.0.min(s.x), m.1.min(s.y)));
    let mut im = Import { steps, index, outs, parents, ai_tools, nodes: Vec::new(), wires: Vec::new(), used: HashSet::new(), min, seq: 0, map: HashMap::new(), trig: String::new(), changed: Vec::new(), todo: Vec::new(), dropped: Vec::new() };

    // The start. n8n can have several (often a test button beside the real start, or separate flows in one file); a
    // routine has one. It can be picked; otherwise the one that reaches the most steps, preferring a start routines have.
    let rank = |t: &str| {
        if TIMES.contains(&t) {
            0
        } else if MAILS.contains(&t) {
            1
        } else if t == "localFileTrigger" {
            2
        } else if t == "manualTrigger" || t == "start" {
            4
        } else {
            3
        }
    };
    let mut trigs: Vec<(usize, Rc<Step>)> = im.steps.iter().filter(|s| is_trigger_type(&s.kind) && !s.off).map(|s| (im.reach(std::slice::from_ref(&s.name)).len(), s.clone())).collect();
    trigs.sort_by(|a, b| b.0.cmp(&a.0).then(rank(&a.1.kind).cmp(&rank(&b.1.kind))));
    let starts: Vec<String> = trigs.iter().map(|t| t.1.name.clone()).collect();
    let main = trigs.iter().find(|t| t.1.name == start).or(trigs.first()).map(|t| t.1.clone());
    if let (Some(m), true) = (&main, trigs.len() > 1) {
        let names = starts.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(", ");
        im.changed(&m.name, format!("It has {} starts in n8n ({names}). A routine has one, so this came in with \"{}\" and the steps it reaches. Import it again to pick another.", starts.len(), m.name));
    }
    let roots: Vec<String>;
    match &main {
        Some(m) => {
            im.trig = im.trigger_node(m);
            let t = im.trig.clone();
            im.map.insert(m.name.clone(), Mapped { entry: None, ..Mapped::new("", vec![vec![exit(&t, "then")]], Some(&t)) });
            roots = vec![m.name.clone()];
        }
        None => {
            // Without a start of its own, the steps nothing runs into start it.
            im.trig = im.new_id();
            let t = im.trig.clone();
            im.nodes.push(json!({ "id": t, "kind": "trigger.manual", "x": 40, "y": 40, "f": {} }));
            im.changed("", "It had no start of its own (n8n ran it from another workflow), so it starts when you press Run now.");
            roots = in_main.iter().filter(|n| !im.parents.contains_key(*n) && !im.step(n).is_some_and(|s| s.off)).cloned().collect();
            if !roots.is_empty() {
                im.map.insert(START.into(), Mapped { entry: None, ..Mapped::new("", vec![vec![exit(&t, "then")]], None) });
                im.outs.push((START.into(), vec![roots.clone()]));
            }
        }
    }
    let reach = im.reach(&roots);

    // Everything else, step by step.
    let (mut count, mut kept) = (0usize, 0usize);
    for s in im.steps.clone() {
        if im.map.contains_key(&s.name) {
            continue;
        }
        if s.kind == "stickyNote" {
            let t = s.p.get("content").and_then(Value::as_str).unwrap_or("");
            im.add(&s, "note", json!({ "text": js::slice(t, 3000) }), 0.0, 0.0);
            continue;
        }
        if !in_main.contains(&s.name) {
            if !ai_part(&s.kind) {
                im.dropped(&s.name, "Nothing was wired to it in n8n, so it was left out.");
            }
            continue;
        }
        if !reach.contains(&s.name) {
            im.dropped(&s.name, "It isn't joined to the start (in n8n it was a side flow, often one an AI step used as a tool), so it was left out.");
            continue;
        }
        count += 1;
        if s.off {
            im.map.insert(s.name.clone(), Mapped::pass(""));
            im.dropped(&s.name, "It was switched off in n8n.");
            continue;
        }
        let m = im.convert(&s);
        if m.pass {
            im.dropped(&s.name, m.why);
        }
        if m.todo.is_empty() {
            kept += 1;
        } else {
            im.todo.push(json!({ "step": s.name, "text": m.todo }));
        }
        im.map.insert(s.name.clone(), m);
    }

    for s in im.steps.clone() {
        if let Some(f) = im.map.get_mut(&s.name).map(|m| std::mem::replace(&mut m.fill, Fill::None)) {
            im.fill(&s, f);
        }
    }
    for n in &im.nodes {
        // One line a step: its first field with a formula that couldn't be turned into a value.
        if let Some((k, _)) = n["f"].as_object().into_iter().flatten().find(|(_, v)| v.as_str().is_some_and(|t| t.contains("[[n8n:"))) {
            let step = some(n.get("note")).unwrap_or(&n["id"]);
            im.todo.push(json!({ "step": step, "node": n["id"], "text": format!("The \"{k}\" field has a formula that couldn't be turned into a value. Rewrite it.") }));
        }
    }

    im.used = im.wires.iter().map(|w| exit(&w.from, &w.out)).collect();
    let mut back = HashSet::new();
    im.back_edges(main.as_ref().map_or(START, |m| m.name.as_str()), &mut HashMap::new(), &mut back);
    let mut fanouts = Vec::new();
    for (name, targets) in im.outs.clone() {
        let Some(exits) = im.map.get(&name).filter(|m| !m.pass).map(|m| m.exits.clone()) else { continue };
        for (i, l) in targets.iter().enumerate() {
            // The end of a loop goes back to "Loop over items" in n8n; For each repeats by itself, so that wire goes.
            let mut to: Vec<String> = Vec::new();
            for x in l.iter().filter(|x| !back.contains(&(name.clone(), x.to_string()))) {
                for e in im.entries(x, &mut HashSet::new()) {
                    if !to.contains(&e) {
                        to.push(e);
                    }
                }
            }
            if to.is_empty() {
                continue;
            }
            for src in exits.get(i).into_iter().flatten() {
                let rest = if im.wire(&src.0, &src.1, &to[0]) { &to[1..] } else { &to[..] };
                if !rest.is_empty() {
                    fanouts.push((src.clone(), rest.to_vec(), name.clone()));
                }
            }
        }
    }
    im.in_a_row(fanouts);
    let mut round = Vec::new();
    im.loops_back(&im.trig.clone(), &mut HashMap::new(), &mut round);
    for (from, out, to) in round {
        if let Some(i) = im.wires.iter().position(|w| w.from == from && w.out == out && w.to == to) {
            im.wires.remove(i);
        }
        let n = im.node(&to).cloned().unwrap_or_default();
        if n["kind"] != "forEach" {
            im.changed(&js::string_or_empty(n.get("note")), WENT_BACK);
        }
    }

    while im.nodes.len() > max {
        match im.nodes.iter().rposition(|n| n["kind"] == "note") {
            Some(i) => im.nodes.remove(i),
            None => return Err(too_many()),
        };
    }
    let wires: Vec<Value> = im.wires.iter().map(|w| json!({ "from": w.from, "out": w.out, "to": w.to })).collect();
    let on = if now.is_empty() { String::new() } else { format!(" on {now}") };
    let routine = clean_routine(&json!({ "id": id, "name": name, "what": format!("Imported from n8n{on}. Check every step before you switch it on."), "nodes": im.nodes, "wires": wires, "from": "n8n" }))?;
    let mut lines = vec![format!("{kept} of {count} step{} came across (or {} needed here).", if count == 1 { "" } else { "s" }, if count == 1 { "wasn't" } else { "weren't" })];
    let things = |n: usize| format!("{n} thing{}", if n == 1 { "" } else { "s" });
    if !im.todo.is_empty() {
        lines.push(format!("{} need{} fixing before it can run (the \"Needs replacing\" steps and the red marks).", things(im.todo.len()), if im.todo.len() == 1 { "s" } else { "" }));
    }
    if !im.changed.is_empty() {
        lines.push(format!("{} work{} a bit differently; see the list below.", things(im.changed.len()), if im.changed.len() == 1 { "s" } else { "" }));
    }
    lines.push("It comes in switched off and needs your OK like any routine.".into());
    let report = json!({
        "name": name, "steps": count, "kept": kept, "changed": im.changed, "todo": im.todo, "dropped": im.dropped,
        "starts": starts, "start": main.map(|m| m.name.clone()).unwrap_or_default(), "lines": lines,
    });
    Ok((routine, report))
}
