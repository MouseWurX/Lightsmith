// Routines (the Routines Hand, off by default): GET and POST /api/routines as hands-routines.js routinesRoute answers
// them, with the store and the checks of src/routines.js (RoutineStore, routineView, the Routines class's create,
// save, approve, setOn, remove, rollback, stop and bringIn of a saved routine) and public/routine-nodes.js
// (cleanRoutine, checkRoutine, graphHash, approvalLines, triggerWords, blankRoutine). The tables come from Bob's own
// files (data/routine-tables.json, written by tools/routine-tables.mjs).
//
// Running a routine (Run now, Test, the once-a-minute look at what starts each one, carrying on after a restart) is
// routine_run.rs, the "routines-run" group: with this group alone Run now and Test answer 501, nothing ever runs, and
// Stop finds nothing running. An n8n workflow brought in is turned into a routine by n8n_import.rs.

use crate::js::{self, get, truthy};
use crate::{n8n_import, Brain, Call, Reply};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// What the routes answer when Node would have thrown: (status, message).
pub(crate) type Res<T> = Result<T, (u16, String)>;

pub(crate) fn tables() -> &'static Value {
    static T: OnceLock<Value> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(include_str!("../data/routine-tables.json")).expect("routine-tables.json is valid JSON"))
}

fn limit(k: &str) -> usize {
    tables()["limits"][k].as_u64().unwrap_or(0) as usize
}

/// The names every JavaScript object has from Object.prototype. Bob looks node kinds, tools and pins up in plain
/// objects (NODES[kind], ROUTINE_TOOLS[tool], outsOf(node)[pin]), so these count as found there, with nothing in them.
const PROTO: &[&str] = &["constructor", "__proto__", "__defineGetter__", "__defineSetter__", "__lookupGetter__", "__lookupSetter__", "hasOwnProperty", "isPrototypeOf", "propertyIsEnumerable", "toString", "toLocaleString", "valueOf"];

/// A lookup in one of Bob's plain objects: Some(the entry), Some(an empty entry) for an Object.prototype name, None.
fn lookup<'a>(table: &'a Value, key: &str) -> Option<&'a Value> {
    static EMPTY: OnceLock<Value> = OnceLock::new();
    table.get(key).or_else(|| PROTO.contains(&key).then(|| EMPTY.get_or_init(|| json!({}))))
}

pub(crate) fn node_def(kind: &str) -> Option<&'static Value> {
    lookup(&tables()["nodes"], kind)
}

/// ROUTINE_TOOLS[tool], the key being String(tool).
pub(crate) fn tool_def(tool: Option<&Value>) -> Option<&'static Value> {
    lookup(&tables()["tools"], &js::string(tool))
}

pub(crate) fn is_trigger(kind: &str) -> bool {
    node_def(kind).is_some_and(|d| d["group"] == "trigger")
}

pub(crate) fn exec_outs(n: &Value) -> Vec<String> {
    match node_def(&s(n, "kind")).and_then(|d| d.get("exec")) {
        Some(Value::Array(a)) => a.iter().map(|x| js::string(Some(x))).collect(),
        _ => vec!["then".into()],
    }
}

/// A node's fields with their types (a tool node's come from its tool).
fn fields_of(n: &Value) -> Map<String, Value> {
    if s(n, "kind") == "tool" {
        let mut m = Map::new();
        m.insert("tool".into(), json!("text"));
        if let Some(Value::Object(f)) = tool_def(at(n, "tool")).and_then(|t| t.get("fields")) {
            m.extend(f.clone());
        }
        return m;
    }
    match node_def(&s(n, "kind")).and_then(|d| d.get("fields")) {
        Some(Value::Object(f)) => f.clone(),
        _ => Map::new(),
    }
}

/// A node's data out pins with their types.
pub(crate) fn outs_of(n: &Value) -> Map<String, Value> {
    if s(n, "kind") == "tool" {
        let mut m = match tool_def(at(n, "tool")).and_then(|t| t.get("out")) {
            Some(Value::Object(o)) => o.clone(),
            _ => json!({ "text": "text" }).as_object().unwrap().clone(),
        };
        m.insert("result".into(), json!("text"));
        m.insert("ok".into(), json!("yesno"));
        return m;
    }
    match node_def(&s(n, "kind")).and_then(|d| d.get("out")) {
        Some(Value::Object(o)) => o.clone(),
        _ => Map::new(),
    }
}

/// outsOf(node)[pin]: a pin named after an Object.prototype name is found on any node (as a function, not a type).
enum Pin {
    Type(String),
    Proto,
    None,
}

fn pin_of(n: &Value, pin: &str) -> Pin {
    match outs_of(n).get(pin) {
        Some(t) => Pin::Type(js::string(Some(t))),
        None if PROTO.contains(&pin) => Pin::Proto,
        None => Pin::None,
    }
}

pub(crate) fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(x) => js::string(Some(x)),
        None => String::new(),
    }
}

/// n.f[k].
fn at<'a>(n: &'a Value, k: &str) -> Option<&'a Value> {
    n.get("f").and_then(|f| f.get(k))
}

/// The characters JavaScript's \s matches.
const JS_SPACE: &str = r"[\t\n\x0B\x0C\r \xA0\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}]";

/// REF: {{n3.text}} references in a field's text.
pub(crate) fn ref_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(&format!(r"\{{\{{{JS_SPACE}*([A-Za-z0-9_-]{{1,40}})\.([A-Za-z0-9_]{{1,40}}){JS_SPACE}*\}}\}}")).unwrap())
}

pub(crate) struct Ref {
    pub(crate) node: String,
    pub(crate) pin: String,
    pub(crate) whole: String,
}

/// refsIn: String(v ?? '').
fn refs_in(v: Option<&Value>) -> Vec<Ref> {
    let t = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    ref_re().captures_iter(&t).map(|c| Ref { node: c[1].to_string(), pin: c[2].to_string(), whole: c[0].to_string() }).collect()
}

/// onlyRef: the field is exactly one reference (a plain data wire), not words around it.
pub(crate) fn only_ref(v: Option<&Value>) -> Option<Ref> {
    let mut r = refs_in(v);
    (r.len() == 1 && js::trim(&js::string(v)) == r[0].whole).then(|| r.remove(0))
}

/// UTF-16 order, as JavaScript compares strings.
fn cmp16(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// graphHash: a fingerprint of what a routine does (its nodes, fields and wires, not where the boxes sit). It is also
/// worked out for the kept versions as they are on disk, so a shape Bob's code can't read fails as it does there.
pub fn graph_hash(r: &Value) -> Res<String> {
    let list = |k: &str| -> Res<Vec<Value>> {
        match r.get(k) {
            None => Ok(vec![]),
            Some(v) if !truthy(Some(v)) => Ok(vec![]),
            Some(Value::Array(a)) => Ok(a.clone()),
            Some(Value::String(t)) => Ok(t.chars().map(|c| json!(c.to_string())).collect()),
            Some(_) => Err((500, format!("r.{k} is not iterable"))),
        }
    };
    let prop = |n: &Value, k: &str| -> Res<Option<Value>> {
        match n {
            Value::Null => Err((500, format!("Cannot read properties of null (reading '{k}')"))),
            Value::Object(o) => Ok(o.get(k).cloned()),
            _ => Ok(None),
        }
    };
    let mut nodes = Vec::new();
    for n in list("nodes")? {
        if prop(&n, "kind")?.is_some_and(|k| k == "note") {
            continue;
        }
        let mut o = Map::new();
        if let Some(id) = prop(&n, "id")? {
            o.insert("id".into(), id);
        }
        if let Some(kind) = prop(&n, "kind")? {
            o.insert("kind".into(), kind);
        }
        let f = prop(&n, "f")?.filter(|f| truthy(Some(f)));
        let mut keys: Vec<(String, Value)> = js::spread(f.as_ref()).into_iter().collect();
        keys.sort_by(|a, b| cmp16(&a.0, &b.0));
        o.insert("f".into(), Value::Object(keys.into_iter().collect()));
        nodes.push(Value::Object(o));
    }
    let id_of = |v: &Value| v.get("id").map(|x| js::string(Some(x))).unwrap_or_default();
    nodes.sort_by(|a, b| cmp16(&id_of(a), &id_of(b)));
    let mut wires = Vec::new();
    for w in list("wires")? {
        let p = |k: &str| -> Res<String> { Ok(js::string(prop(&w, k)?.as_ref())) };
        wires.push(format!("{}.{}>{}", p("from")?, p("out")?, p("to")?));
    }
    wires.sort_by(|a, b| cmp16(a, b));
    let mut v = json!({ "nodes": nodes, "wires": wires });
    js::normalize(&mut v);
    let text = crate::saving::compact(&v);
    let mut h: u32 = 0x811c9dc5;
    let mut len = 0usize;
    for u in text.encode_utf16() {
        h ^= u32::from(u);
        h = h.wrapping_mul(0x01000193);
        len += 1;
    }
    Ok(format!("{h:08x}{len:x}"))
}

pub(crate) fn plain_id(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 40 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// cleanRoutine: only known keys, sizes capped. Errs on a broken shape.
pub fn clean_routine(raw: &Value) -> Result<Value, String> {
    if !truthy(Some(raw)) || !(raw.is_object() || raw.is_array()) {
        return Err("That isn't a routine.".into());
    }
    let id = js::trim(&js::string_or_empty(get(raw, "id"))).to_string();
    if !plain_id(&id) {
        return Err("A routine needs an id of letters, numbers, - or _.".into());
    }
    let max_field = limit("field");
    let nodes: Vec<Value> = match get(raw, "nodes") {
        Some(Value::Array(a)) => a.iter().take(limit("nodes") + 1).map(|n| clean_node(n, max_field)).collect(),
        _ => vec![],
    };
    let wires: Vec<Value> = match get(raw, "wires") {
        Some(Value::Array(a)) => a
            .iter()
            .take(limit("wires") + 1)
            .map(|w| {
                let g = |k: &str, or: &str| if truthy(w.get(k)) { js::string(w.get(k)) } else { or.to_string() };
                json!({ "from": g("from", ""), "out": g("out", "then"), "to": g("to", "") })
            })
            .collect(),
        _ => vec![],
    };
    let name = js::slice(js::trim(&if truthy(get(raw, "name")) { js::string(get(raw, "name")) } else { "New routine".into() }), 80);
    let mut o = json!({
        "bobRoutine": tables()["format"],
        "id": id,
        "name": if name.is_empty() { "New routine".to_string() } else { name },
        "what": js::slice(&js::string_or_empty(get(raw, "what")), 600),
        "nodes": nodes,
        "wires": wires,
    });
    if truthy(get(raw, "from")) {
        o["from"] = json!(js::slice(&js::string(get(raw, "from")), 200));
    }
    Ok(o)
}

fn clean_node(n: &Value, max_field: usize) -> Value {
    let g = |k: &str| n.as_object().and_then(|o| o.get(k));
    let mut f = Map::new();
    let fields = g("f").filter(|v| truthy(Some(v)) && (v.is_object() || v.is_array()));
    for (k, v) in js::spread(fields) {
        if k.is_empty() || k.chars().count() > 40 || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let v = match v {
            Value::Number(_) | Value::Bool(_) => v,
            Value::Null => json!(""),
            x => json!(js::slice(&js::string(Some(&x)), max_field)),
        };
        f.insert(k, v);
    }
    let coord = |k: &str| {
        let x = js::number(g(k));
        js::num(js::round(if x.is_nan() || x == 0.0 { 0.0 } else { x }))
    };
    let mut o = json!({
        "id": js::trim(&js::string_or_empty(g("id"))),
        "kind": js::string_or_empty(g("kind")),
        "x": coord("x"),
        "y": coord("y"),
        "f": Value::Object(f),
    });
    if truthy(g("note")) {
        o["note"] = json!(js::slice(&js::string(g("note")), 300));
    }
    let mut o = o;
    js::normalize(&mut o);
    o
}

/// checkRoutine: every problem, each tied to a node where it has one. `tools` is the tool names this computer has.
pub fn check_routine(r: &Value, tools: Option<&[String]>, after_mail: Option<&[String]>) -> Res<Vec<Value>> {
    let mut out: Vec<Value> = Vec::new();
    let mut say = |node: &str, text: String| out.push(json!({ "node": node, "text": text }));
    let empty = vec![];
    let nodes = r["nodes"].as_array().unwrap_or(&empty);
    let wires = r["wires"].as_array().unwrap_or(&empty);
    let id = |n: &Value| s(n, "id");
    let mut by_id: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    if nodes.is_empty() {
        say("", "Add a \"Starts when\" node and at least one step.".into());
    }
    if nodes.len() > limit("nodes") {
        say("", format!("Up to {} nodes in one routine.", limit("nodes")));
    }
    if wires.len() > limit("wires") {
        say("", format!("Up to {} wires in one routine.", limit("wires")));
    }
    for (i, n) in nodes.iter().enumerate() {
        if !plain_id(&id(n)) {
            say("", "A node has a broken id.".into());
            continue;
        }
        if by_id.contains_key(&id(n)) {
            say(&id(n), "Two nodes share this id.".into());
        }
        by_id.insert(id(n), i);
        if node_def(&s(n, "kind")).is_none() {
            say(&id(n), format!("\"{}\" isn't a node Bob knows.", s(n, "kind")));
        }
    }
    let node = |k: &str| by_id.get(k).map(|&i| &nodes[i]);
    let triggers: Vec<&Value> = nodes.iter().filter(|n| is_trigger(&s(n, "kind"))).collect();
    if !nodes.is_empty() && triggers.len() != 1 {
        let at = triggers.get(1).map(|n| id(n)).filter(|x| !x.is_empty()).unwrap_or_default();
        say(&at, if triggers.is_empty() { "Add one \"Starts when\" node: it says when the routine runs.".into() } else { "Only one \"Starts when\" node per routine.".into() });
    }
    let w = |x: &Value, k: &str| s(x, k);
    let mut from_pin = std::collections::HashSet::new();
    for x in wires {
        let (a, b) = (node(&w(x, "from")), node(&w(x, "to")));
        let (Some(a), Some(b)) = (a, b) else {
            let at = a.map(id).filter(|v| !v.is_empty()).or_else(|| b.map(id).filter(|v| !v.is_empty())).unwrap_or_default();
            say(&at, "A wire is joined to a node that isn't there.".into());
            continue;
        };
        let out_pin = w(x, "out");
        if !exec_outs(a).contains(&out_pin) {
            say(&id(a), format!("This node has no \"{out_pin}\" pin."));
        }
        if node_def(&s(b, "kind")).is_some_and(|d| d.get("input") == Some(&Value::Bool(false))) {
            say(&id(b), "Nothing can run into a \"Starts when\" node.".into());
        }
        if w(x, "from") == w(x, "to") {
            say(&id(a), "A node can't be wired to itself.".into());
        }
        let k = format!("{}.{}", w(x, "from"), out_pin);
        if from_pin.contains(&k) {
            say(&id(a), format!("The \"{out_pin}\" pin can only go to one place. Use more nodes after it instead."));
        }
        from_pin.insert(k);
    }
    let next = |from: &str| -> Vec<String> { wires.iter().filter(|x| w(x, "from") == from).map(|x| w(x, "to")).collect() };
    let mut reach = std::collections::HashSet::new();
    if let Some(t) = triggers.first() {
        let mut stack = vec![id(t)];
        while let Some(i) = stack.pop() {
            if !reach.insert(i.clone()) {
                continue;
            }
            stack.extend(next(&i));
        }
    }
    for (i, n) in nodes.iter().enumerate() {
        let kind = s(n, "kind");
        if !is_trigger(&kind) && kind != "note" && by_id.get(&id(n)) == Some(&i) && node_def(&kind).is_some() && !reach.contains(&id(n)) {
            say(&id(n), "Nothing runs into this node, so it would never run. Wire a white \"then\" pin into it.".into());
        }
    }
    if let Some(t) = triggers.first() {
        // 1: being visited, 2: done.
        fn visit(i: &str, wires: &[Value], state: &mut std::collections::HashMap<String, u8>, found: &mut Vec<String>) {
            state.insert(i.to_string(), 1);
            for x in wires.iter().filter(|x| s(x, "from") == i) {
                let to = s(x, "to");
                if state.get(&to) == Some(&1) {
                    found.push(to);
                    continue;
                }
                if !state.contains_key(&to) {
                    visit(&to, wires, state, found);
                }
            }
            state.insert(i.to_string(), 2);
        }
        let mut found = Vec::new();
        visit(&id(t), wires, &mut std::collections::HashMap::new(), &mut found);
        for to in found {
            say(&to, "These wires go round in a circle, which would run forever. Use For each to repeat.".into());
        }
    }
    let uses_mail = nodes.iter().any(|n| node_def(&s(n, "kind")).is_some_and(|d| truthy(d.get("mail"))) || (s(n, "kind") == "tool" && tool_def(at(n, "tool")).is_some_and(|t| truthy(t.get("mail")))));
    let pin_label = |t: &str| tables()["pins"][t]["label"].as_str().unwrap_or("").to_lowercase();
    let trig_id = triggers.first().map(|t| id(t));
    for n in nodes {
        let kind = s(n, "kind");
        if node_def(&kind).is_none() || kind == "note" {
            continue;
        }
        let nid = id(n);
        let fv = |k: &str| at(n, k);
        let ftext = |k: &str| js::string_or_empty(fv(k));
        if kind == "todo" {
            let was = if truthy(fv("was")) { format!(" (\"{}\")", js::slice(&js::string(fv("was")), 80)) } else { String::new() };
            let why = if truthy(fv("why")) { format!(": {}", js::slice(&js::string(fv("why")), 200)) } else { String::new() };
            say(&nid, format!("Bob can't do this step{was}{why}. Replace it with Bob's own boxes or remove it."));
        }
        if let Some(Value::Object(f)) = n.get("f") {
            for (k, v) in f {
                if checks().unconverted.is_match(&js::string(Some(v))) {
                    say(&nid, format!("The \"{k}\" field still has a formula from the import that Bob can't work out (in [[ ]]). Rewrite it with values from the list."));
                }
            }
        }
        if kind == "tool" {
            let t = tool_def(fv("tool"));
            let label = || t.and_then(|t| t.get("label")).map(|l| js::string(Some(l))).unwrap_or_else(|| "undefined".into());
            if !truthy(fv("tool")) {
                say(&nid, "Pick which tool this node uses.".into());
            } else if t.is_none() {
                say(&nid, format!("\"{}\" can't be used in a routine.", js::string(fv("tool"))));
            } else if tools.is_some_and(|l| !fv("tool").and_then(Value::as_str).is_some_and(|x| l.iter().any(|y| y == x))) {
                say(&nid, format!("The tool \"{}\" isn't on this replicant matrix right now.", label()));
            }
            if uses_mail && t.is_some() && after_mail.is_some_and(|l| !fv("tool").and_then(Value::as_str).is_some_and(|x| l.iter().any(|y| y == x))) {
                say(&nid, format!("This routine reads e-mail, and an e-mail can hide orders, so \"{}\" is off in it (the mail lock).", label()));
            }
        }
        for (k, ty) in fields_of(n) {
            let ty = js::string(Some(&ty));
            for rf in refs_in(fv(&k)) {
                let Some(src) = node(&rf.node) else {
                    say(&nid, format!("The \"{k}\" field is wired to a node that isn't there ({}).", rf.node));
                    continue;
                };
                let pin_type = match pin_of(src, &rf.pin) {
                    Pin::Type(t) => t,
                    Pin::Proto => return Err((500, "Cannot read properties of undefined (reading 'label')".into())),
                    Pin::None => {
                        say(&nid, format!("The \"{k}\" field is wired to a pin \"{}\" that {} doesn't have.", rf.pin, id(src)));
                        continue;
                    }
                };
                let accepts = tables()["accepts"].get(&ty).or_else(|| tables()["accepts"].get("text")).and_then(Value::as_array).cloned().unwrap_or_default();
                if !accepts.iter().any(|a| a == pin_type.as_str()) {
                    say(&nid, format!("The \"{k}\" field takes {}, not {}.", pin_label(&ty), pin_label(&pin_type)));
                }
                if !runs_before(nodes, wires, trig_id.as_deref(), &id(src), &nid) {
                    say(&nid, format!("The \"{k}\" field uses {}, which doesn't always run before this node.", id(src)));
                }
                if (rf.pin == "item" || rf.pin == "index") && s(src, "kind") == "forEach" && !inside_each(wires, &id(src), &nid) {
                    say(&nid, format!("\"{}\" from {} only exists inside its \"each\" steps.", rf.pin, id(src)));
                }
            }
            if ty == "list" && truthy(fv(&k)) && only_ref(fv(&k)).is_none() {
                say(&nid, format!("The \"{k}\" field needs a list wired into it."));
            }
        }
        if kind == "trigger.time" {
            let t = ftext("type");
            if !["once", "daily", "weekly", "interval"].contains(&t.as_str()) {
                say(&nid, "Pick how often: once, daily, weekly or interval.".into());
            } else if t == "interval" && js::number(fv("everyMinutes")).partial_cmp(&5.0).is_none_or(|o| o.is_lt()) {
                say(&nid, "Every so many minutes needs at least 5.".into());
            } else if t != "interval" && !checks().at.is_match(&ftext("at")) {
                say(&nid, "Set the time, like 09:00.".into());
            }
            if t == "once" && !checks().date.is_match(&ftext("date")) {
                say(&nid, "Set the date, like 2026-12-01.".into());
            }
            if t == "weekly" && js::trim(&ftext("days")).is_empty() {
                say(&nid, "Pick the days, like mon, thu.".into());
            }
        }
        if kind == "trigger.file" && !checks().drive.is_match(&ftext("folder")) {
            say(&nid, "Give the whole path of the folder to watch.".into());
        }
        if kind == "trigger.page" && !checks().web.is_match(&ftext("url")) {
            say(&nid, "Give the page's address, starting with https://.".into());
        }
        if kind == "if" && !["contains", "equals", "empty", "notEmpty", "yes", "more", "less"].contains(&ftext("test").as_str()) {
            say(&nid, "Pick a test.".into());
        }
        if kind == "wait" && only_ref(fv("seconds")).is_none() {
            let x = js::number(fv("seconds"));
            if !(x >= 0.0 && x <= limit("waitS") as f64) {
                say(&nid, format!("Wait between 0 and {} seconds.", limit("waitS")));
            }
        }
        if kind == "brain" && js::trim(&ftext("question")).is_empty() {
            say(&nid, "Write the question for the brain.".into());
        }
        if kind == "out.file" && js::trim(&ftext("name")).is_empty() {
            say(&nid, "Give the file a name, like report.md.".into());
        }
        if kind == "out.file" && checks().bad_name.is_match(&ref_re().replace_all(&ftext("name"), "x")) {
            say(&nid, "The file name can't have \\ / : * ? \" < > | in it (it always goes in the routine's own folder).".into());
        }
    }
    Ok(out)
}

/// The patterns checkRoutine tests fields with (JavaScript's \d is ASCII digits, as here).
struct Checks {
    unconverted: Regex,
    at: Regex,
    date: Regex,
    drive: Regex,
    web: Regex,
    bad_name: Regex,
}

fn checks() -> &'static Checks {
    static C: OnceLock<Checks> = OnceLock::new();
    C.get_or_init(|| Checks {
        unconverted: Regex::new(r"\[\[n8n:(?s:.)*?\]\]").unwrap(),
        at: Regex::new(r"^[0-9]{1,2}:[0-9]{2}$").unwrap(),
        date: Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$").unwrap(),
        drive: Regex::new(r"^([a-zA-Z]:[\\/]|/)").unwrap(),
        web: Regex::new(r"(?i-u)^https?://").unwrap(),
        bad_name: Regex::new(r#"[\\/:*?"<>|]|^\.+$"#).unwrap(),
    })
}

/// runsBefore: every exec path from the trigger to b passes through a.
fn runs_before(_nodes: &[Value], wires: &[Value], trig: Option<&str>, a: &str, b: &str) -> bool {
    let Some(trig) = trig else { return false };
    if a == trig {
        return true;
    }
    let mut seen = std::collections::HashSet::from([a.to_string()]);
    let mut stack = vec![trig.to_string()];
    while let Some(i) = stack.pop() {
        if i == b {
            return false;
        }
        if !seen.insert(i.clone()) {
            continue;
        }
        stack.extend(wires.iter().filter(|x| s(x, "from") == i).map(|x| s(x, "to")));
    }
    true
}

/// insideEach: b is among the steps a For each's "each" pin runs.
fn inside_each(wires: &[Value], each: &str, b: &str) -> bool {
    let Some(start) = wires.iter().find(|x| s(x, "from") == each && s(x, "out") == "each").map(|x| s(x, "to")) else { return false };
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![start];
    while let Some(i) = stack.pop() {
        if i == b {
            return true;
        }
        if i == each || !seen.insert(i.clone()) {
            continue;
        }
        stack.extend(wires.iter().filter(|x| s(x, "from") == i).map(|x| s(x, "to")));
    }
    false
}

/// fieldWords: a field as the OK card says it.
fn field_words(v: Option<&Value>) -> String {
    if let Some(r) = only_ref(v) {
        return format!("the {} from {}", r.pin, r.node);
    }
    let t = ref_re().replace_all(&js::string(v), |c: &regex::Captures| format!("<{} from {}>", &c[2], &c[1])).into_owned();
    format!("\"{}\"", js::slice(&t, 80))
}

/// triggerWords.
pub fn trigger_words(n: &Value) -> String {
    let f = |k: &str| at(n, k);
    let w = |k: &str| js::string(f(k));
    match s(n, "kind").as_str() {
        "trigger.manual" => "when you press Run now".into(),
        "trigger.time" => match w("type").as_str() {
            "interval" if f("type").is_some() => format!("every {} minutes", w("everyMinutes")),
            "once" if f("type").is_some() => format!("once, {} at {}", w("date"), w("at")),
            "weekly" if f("type").is_some() => format!("every {} at {}", w("days"), w("at")),
            _ => format!("every day at {}", w("at")),
        },
        "trigger.file" => format!("when a new file{} turns up in {}", if truthy(f("pattern")) { format!(" like {}", w("pattern")) } else { String::new() }, w("folder")),
        "trigger.mail" => format!(
            "when new e-mail comes in{}{}",
            if truthy(f("from")) { format!(" from {}", w("from")) } else { String::new() },
            if truthy(f("subject")) { format!(" with \"{}\" in the subject", w("subject")) } else { String::new() }
        ),
        "trigger.page" => format!("when {}{} changes", if truthy(f("find")) { format!("\"{}\" on ", w("find")) } else { String::new() }, w("url")),
        k => k.to_string(),
    }
}

/// approvalLines: what switching on lets the routine do, in plain lines for the OK card.
pub fn approval_lines(r: &Value) -> Res<Vec<Value>> {
    let mut lines = Vec::new();
    let empty = vec![];
    let nodes = r["nodes"].as_array().unwrap_or(&empty);
    if let Some(t) = nodes.iter().find(|n| is_trigger(&s(n, "kind"))) {
        lines.push(json!({ "kind": "start", "text": format!("Starts: {}", trigger_words(t)) }));
    }
    for n in nodes {
        let f = |k: &str| at(n, k);
        let nid = s(n, "id");
        match s(n, "kind").as_str() {
            "tool" => {
                let Some(t) = tool_def(f("tool")) else { continue };
                let Some(Value::Object(fields)) = t.get("fields") else {
                    return Err((500, "Cannot convert undefined or null to object".into()));
                };
                let inputs: Vec<String> = fields.keys().filter(|k| f(k).is_some_and(|v| v != "")).map(|k| format!("{k}: {}", field_words(f(k)))).collect();
                let look = t["risk"] == "look";
                let label = js::string(t.get("label"));
                let text = format!("{}: {label}{}", if look { "Looks" } else { "Changes" }, if inputs.is_empty() { String::new() } else { format!(" ({})", inputs.join(", ")) });
                lines.push(json!({ "kind": if look { "look" } else { "change" }, "node": nid, "text": text, "data": fields.keys().any(|k| !refs_in(f(k)).is_empty()) }));
            }
            "brain" => lines.push(json!({ "kind": "brain", "node": nid, "text": format!("Asks the brain: \"{}\" (it only answers; it can't add steps)", js::slice(&js::string_or_empty(f("question")), 120)) })),
            "out.file" => lines.push(json!({ "kind": "change", "node": nid, "text": format!("Saves {} in the routine's own folder{}", field_words(f("name")), if f("add") == Some(&Value::Bool(true)) { " (adding to it)" } else { "" }), "data": !refs_in(f("name")).is_empty() })),
            "out.notice" => lines.push(json!({ "kind": "change", "node": nid, "text": "Adds to your notice board" })),
            "out.made" => lines.push(json!({ "kind": "change", "node": nid, "text": format!("Adds {} to Made by Bob", field_words(f("path"))) })),
            "out.tap" => lines.push(json!({ "kind": "tell", "node": nid, "text": "Taps you on the shoulder" })),
            "out.chat" => lines.push(json!({ "kind": "tell", "node": nid, "text": "Posts in the Routines chat" })),
            _ => {}
        }
    }
    Ok(lines)
}

/// blankRoutine: just a Run now start.
pub fn blank_routine(id: &str, name: &str) -> Value {
    json!({ "bobRoutine": tables()["format"], "id": id, "name": name, "what": "", "nodes": [{ "id": "n1", "kind": "trigger.manual", "x": 80, "y": 120, "f": {} }], "wires": [] })
}

// ---- The store (routines.js RoutineStore) ------------------------------------------------------------------------

const MAX_ROUTINES: usize = 100;
pub(crate) const KEEP_RUNS: usize = 50;
const KEEP_VERSIONS: usize = 30;

pub struct Store {
    dir: PathBuf,
}

/// readJson: JSON.parse(stripBom(...)), the fallback on any failure.
fn read(p: &Path) -> Option<Value> {
    js::read_json(p)
}

fn write(p: &Path, v: &Value, spaces: usize) -> Res<()> {
    crate::saving::save_json(p, v, spaces).map_err(|e| (400, e.to_string()))
}

impl Store {
    pub fn new(data_dir: &Path) -> Self {
        Store { dir: data_dir.join("routines") }
    }
    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }
    fn state_file(&self) -> PathBuf {
        self.dir.join("state.json")
    }
    pub(crate) fn state(&self) -> Map<String, Value> {
        match read(&self.state_file()) {
            Some(Value::Object(o)) => o,
            _ => Map::new(),
        }
    }
    /// setState: read, change and write state.json as one step. Node does this on its one thread; here the minute look
    /// and runs ending on other threads change it at once, so the brain's changes take turns (a change made between
    /// another's read and write would be lost: a folder's seen files, or a routine's OK).
    pub(crate) fn set_state(&self, id: &str, patch: &[(&str, Option<Value>)]) -> Res<()> {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let mut st = self.state();
        let mut one = js::spread(st.get(id).filter(|v| truthy(Some(v))));
        for (k, v) in patch {
            match v {
                Some(v) => {
                    one.insert(k.to_string(), v.clone());
                }
                None => {
                    one.shift_remove(*k);
                }
            }
        }
        st.insert(id.to_string(), Value::Object(one));
        std::fs::create_dir_all(&self.dir).map_err(|e| (400, e.to_string()))?;
        write(&self.state_file(), &Value::Object(st), 1)
    }
    /// The routine files' ids, in name order (Node takes the folder's own order).
    pub(crate) fn ids(&self) -> Vec<String> {
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return vec![] };
        let mut ids: Vec<String> = rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|f| f != "state.json" && f.strip_suffix(".json").is_some_and(plain_id))
            .map(|f| f[..f.len() - 5].to_string())
            .collect();
        ids.sort();
        ids
    }
    pub fn get(&self, id: &str) -> Option<Value> {
        if !plain_id(id) {
            return None;
        }
        let raw = read(&self.file(id)).filter(|v| truthy(Some(v)))?;
        clean_routine(&raw).ok()
    }
    pub fn list(&self) -> Vec<Value> {
        let mut l: Vec<Value> = self.ids().iter().filter_map(|id| self.get(id)).collect();
        l.sort_by(|a, b| crate::settings::locale_cmp(&s(a, "name"), &s(b, "name")));
        l
    }
    fn save(&self, raw: &Value) -> Res<Value> {
        let r = clean_routine(raw).map_err(|e| (400, e))?;
        let old = self.get(&s(&r, "id"));
        if old.is_none() && self.ids().len() >= MAX_ROUTINES {
            return Err((400, format!("Up to {MAX_ROUTINES} routines.")));
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| (400, e.to_string()))?;
        write(&self.file(&s(&r, "id")), &r, 1)?;
        let changed = match &old {
            None => true,
            Some(o) => graph_hash(o)? != graph_hash(&r)?,
        };
        if changed {
            self.keep_version(&r)?;
        }
        Ok(r)
    }
    fn keep_version(&self, r: &Value) -> Res<()> {
        let d = self.dir.join("versions").join(s(r, "id"));
        std::fs::create_dir_all(&d).map_err(|e| (400, e.to_string()))?;
        let have = self.versions(&s(r, "id"))?;
        if have.first().is_some_and(|v| v["hash"] == graph_hash(r).unwrap_or_default()) {
            return Ok(());
        }
        let n = have.first().map(|v| js::number(v.get("n"))).filter(|n| *n != 0.0 && !n.is_nan()).unwrap_or(0.0) + 1.0;
        let mut kept = r.clone();
        kept["savedAt"] = js::num(js::now_ms().floor());
        write(&d.join(format!("{}.json", js::num_text(n))), &kept, 1)?;
        for v in have.iter().skip(KEEP_VERSIONS - 1) {
            let _ = std::fs::remove_file(d.join(format!("{}.json", js::num_text(js::number(v.get("n"))))));
        }
        Ok(())
    }
    pub fn versions(&self, id: &str) -> Res<Vec<Value>> {
        let d = self.dir.join("versions").join(id);
        let mut files: Vec<String> = std::fs::read_dir(&d).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        files.retain(|f| f.strip_suffix(".json").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())));
        files.sort();
        let mut out = Vec::new();
        for f in files {
            let Some(v) = read(&d.join(&f)).filter(|v| truthy(Some(v))) else { continue };
            let nodes = match v.get("nodes") {
                Some(Value::Array(a)) => json!(a.len()),
                Some(Value::String(t)) => json!(js::len16(t)),
                Some(x) if truthy(Some(x)) => Value::Null,
                _ => json!(0),
            };
            let mut o = json!({ "n": js::num(js::str_number(&f[..f.len() - 5])), "at": js::or(v.get("savedAt"), &json!(0)).clone(), "hash": graph_hash(&v)? });
            // (v.nodes || []).length: undefined (left out) for a value with no length.
            if !nodes.is_null() {
                o["nodes"] = nodes;
            }
            out.push(o);
        }
        out.sort_by(|a, b| js::number(b.get("n")).partial_cmp(&js::number(a.get("n"))).unwrap_or(std::cmp::Ordering::Equal));
        Ok(out)
    }
    fn rollback(&self, id: &str, n: Option<&Value>) -> Res<Value> {
        let name = js::num_text(js::round(js::number(n)));
        let v = read(&self.dir.join("versions").join(id).join(format!("{name}.json"))).filter(|v| truthy(Some(v))).ok_or((400, "That version isn't kept any more.".to_string()))?;
        let mut r = js::spread(Some(&v));
        r.shift_remove("savedAt");
        r.insert("id".into(), json!(id));
        let clean = clean_routine(&Value::Object(r)).map_err(|e| (400, e))?;
        write(&self.file(id), &clean, 1)?;
        let now = self.get(id).ok_or((400, "No such routine.".to_string()))?;
        self.keep_version(&now)?;
        self.get(id).ok_or((400, "No such routine.".to_string()))
    }
    fn remove(&self, id: &str) -> Res<bool> {
        if self.get(id).is_none() {
            return Ok(false);
        }
        let _ = std::fs::remove_file(self.file(id));
        let mut st = self.state();
        st.shift_remove(id);
        write(&self.state_file(), &Value::Object(st), 1)?;
        Ok(true)
    }
    fn runs_dir(&self, id: &str) -> PathBuf {
        self.dir.join("runs").join(id)
    }
    /// runs: the newest 50 (older run files are deleted, as Node does on every read), in full or in short.
    pub fn runs(&self, id: &str, full: bool) -> Res<Vec<Value>> {
        let d = self.runs_dir(id);
        let mut files: Vec<String> = std::fs::read_dir(&d).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".json")).collect()).unwrap_or_default();
        files.sort_by(|a, b| cmp16(b, a));
        for f in files.iter().skip(KEEP_RUNS) {
            let _ = std::fs::remove_file(d.join(f));
        }
        let mut out = Vec::new();
        for f in files.iter().take(KEEP_RUNS) {
            let Some(r) = read(&d.join(f)).filter(|v| truthy(Some(v))) else { continue };
            if full {
                out.push(r);
                continue;
            }
            let steps = match r.get("steps") {
                Some(Value::Array(a)) => Some(json!(a.len())),
                Some(Value::String(t)) => Some(json!(js::len16(t))),
                None => return Err((500, "Cannot read properties of undefined (reading 'length')".into())),
                Some(Value::Null) => return Err((500, "Cannot read properties of null (reading 'length')".into())),
                Some(_) => None,
            };
            let mut o = Map::new();
            for k in ["id", "startedAt", "endedAt", "status", "dry", "error"] {
                if let Some(v) = r.get(k) {
                    o.insert(k.into(), v.clone());
                }
            }
            if let Some(n) = steps {
                o.insert("steps".into(), n);
            }
            if let Some(v) = r.get("at") {
                o.insert("at".into(), v.clone());
            }
            out.push(Value::Object(o));
        }
        Ok(out)
    }
    /// saveRun: a run's state, after every step (compact, through a temp file).
    pub(crate) fn save_run(&self, run: &Value) -> Res<()> {
        let d = self.runs_dir(&s(run, "routine"));
        std::fs::create_dir_all(&d).map_err(|e| (400, e.to_string()))?;
        let id: String = s(run, "id").chars().take(8).collect();
        write(&d.join(format!("{}-{id}.json", js::string(run.get("startedAt")))), run, 0)
    }
    /// unfinished: runs that were cut off (Bob closed, or the computer slept, mid-run), to carry on at the next start.
    pub(crate) fn unfinished(&self) -> Vec<Value> {
        self.ids().iter().flat_map(|id| self.runs(id, true).unwrap_or_default()).filter(|r| r.get("status").and_then(Value::as_str) == Some("running") && !truthy(r.get("dry"))).collect()
    }
    pub(crate) fn run(&self, id: &str, run_id: &str) -> Res<Option<Value>> {
        Ok(self.runs(id, true)?.into_iter().find(|r| r.get("id").and_then(Value::as_str) == Some(run_id)))
    }
}

// ---- The view (routineView, routinesView) ------------------------------------------------------------------------

/// toolsHere: the routine tools Node's tool table has. Every one of them is in it in every home (tools.js
/// buildTools, more-tools.js, the Hands' tools: a switch only hides a tool from the brain), so all of them.
fn tools_here() -> Vec<String> {
    tables()["tools"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()
}

fn after_mail() -> Vec<String> {
    tables()["afterMail"].as_array().map(|a| a.iter().map(|x| js::string(Some(x))).collect()).unwrap_or_default()
}

/// routineView: what the editor and Settings show for one routine.
pub(crate) fn view(store: &Store, r: &Value) -> Res<Value> {
    let state = store.state();
    let empty = json!({});
    let st = state.get(&s(r, "id")).filter(|v| truthy(Some(v))).unwrap_or(&empty);
    let g = |k: &str| st.as_object().and_then(|o| o.get(k));
    let hash = graph_hash(r)?;
    let problems = check_routine(r, Some(&tools_here()), Some(&after_mail()))?;
    let ok = g("approved").filter(|a| truthy(Some(a)));
    let approved = ok.is_some_and(|a| a.get("hash").and_then(Value::as_str) == Some(hash.as_str()));
    let trig = r["nodes"].as_array().and_then(|l| l.iter().find(|n| is_trigger(&s(n, "kind"))));
    let mut o = r.as_object().cloned().unwrap_or_default();
    o.insert("hash".into(), json!(hash));
    o.insert("problems".into(), json!(problems));
    o.insert("approved".into(), json!(approved));
    if approved {
        // st.approved.at: left out when it isn't there (JSON drops undefined).
        if let Some(a) = ok.and_then(|a| a.get("at")) {
            o.insert("approvedAt".into(), a.clone());
        }
    } else {
        o.insert("approvedAt".into(), json!(0));
    }
    o.insert("changedSinceOk".into(), json!(ok.is_some() && !approved));
    o.insert("on".into(), json!(g("on") == Some(&Value::Bool(true)) && approved && problems.is_empty()));
    o.insert("paused".into(), js::or(g("paused"), &json!("")).clone());
    o.insert("fails".into(), js::or(g("fails"), &json!(0)).clone());
    o.insert("lastRun".into(), js::or(g("lastRun"), &Value::Null).clone());
    o.insert("nextDue".into(), js::or(g("nextDue"), &json!(0)).clone());
    o.insert("starts".into(), json!(trig.map(trigger_words).unwrap_or_default()));
    o.insert("lines".into(), json!(approval_lines(r)?));
    Ok(Value::Object(o))
}

pub(crate) fn list(store: &Store) -> Res<Vec<Value>> {
    store.list().iter().map(|r| view(store, r)).collect()
}

pub(crate) fn get_view(store: &Store, id: &str) -> Res<Option<Value>> {
    store.get(id).map(|r| view(store, &r)).transpose()
}

/// Where "Save to a file" results go: Documents/Bob/Routines (routinesOut in config.json, as in tests), the folder
/// above each routine's own.
fn out_root(b: &Brain, cfg: &Value) -> String {
    let base = match cfg.get("routinesOut") {
        Some(Value::String(x)) if !x.is_empty() => PathBuf::from(x),
        _ => js::join(&b.machine.home_dir, &["Documents", "Bob", "Routines"]),
    };
    js::ps(&js::resolve(&base))
}

pub(crate) fn hand_on(b: &Brain, cfg: &Value) -> bool {
    crate::hands::hand_on(cfg, "routines", b.machine.os())
}

pub(crate) fn full_view(b: &Brain, cfg: &Value, store: &Store) -> Res<Value> {
    let t = tables();
    let tools: Map<String, Value> = t["tools"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| {
            let mut o = v.as_object().cloned().unwrap_or_default();
            o.insert("here".into(), json!(true));
            (k.clone(), Value::Object(o))
        })
        .collect();
    Ok(json!({
        "on": hand_on(b, cfg), "label": t["label"], "list": list(store)?, "nodes": t["nodes"], "tools": tools,
        "groups": t["groups"], "pins": t["pins"], "accepts": t["accepts"], "afterMail": t["afterMail"], "outFolder": out_root(b, cfg),
    }))
}

pub(crate) fn fail((status, msg): (u16, String)) -> Reply {
    Reply::err(status, &msg)
}

/// GET /api/routines: the brief (Bob's menu), one run, one routine with its versions and runs, or everything.
pub fn get_routines(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let store = Store::new(Path::new(cfg.get("dataDir").and_then(Value::as_str).unwrap_or("")));
    let q = |k: &str| c.q(k).filter(|v| !v.is_empty());
    let answer = || -> Res<Reply> {
        if q("brief").is_some() {
            return Ok(Reply::ok(json!({ "on": hand_on(b, &cfg), "count": store.list().len() })));
        }
        if let (Some(id), Some(run)) = (q("id"), q("run")) {
            // Nothing runs here before the cut-over, so a run is always read from its file.
            return Ok(match store.run(id, run)? {
                Some(r) => Reply::ok(r),
                None => Reply::json(404, json!({ "error": "No such run." })),
            });
        }
        if let Some(id) = q("id") {
            return Ok(match get_view(&store, id)? {
                Some(v) => Reply::ok(json!({ "routine": v, "versions": store.versions(id)?, "runs": store.runs(id, false)?, "running": "" })),
                None => Reply::json(404, json!({ "error": "No such routine." })),
            });
        }
        Ok(Reply::ok(full_view(b, &cfg, &store)?))
    };
    answer().unwrap_or_else(fail)
}

fn new_id() -> String {
    format!("r{}", crate::agent::live::random_bytes(5).iter().map(|x| format!("{x:02x}")).collect::<String>())
}

/// POST /api/routines: { create } | { save } | { bringIn, start } | { remove } | { approve, hash } | { id, on } | { rollback,
/// version } | { stop } | { runNow } | { test }, the first one present. From another computer only switching one off,
/// Run now and Stop.
pub fn post_routines(b: &Brain, c: &Call) -> Reply {
    let body = c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}));
    let has = |k: &str| truthy(body.get(k));
    let remote_ok = (has("id") && body.get("on") == Some(&Value::Bool(false))) || has("runNow") || has("stop");
    if !c.local && !remote_ok {
        return Reply::err(403, "Routines can only be made, changed or switched on on this replicant matrix itself.");
    }
    if body.get("create").is_none() && !["save", "bringIn", "remove", "approve"].iter().any(|k| has(k)) && !(has("id") && body.get("on").is_some()) && !has("rollback") && !has("stop") && (has("runNow") || has("test")) {
        return Reply::err(501, "Running a routine (Run now, Test) is not ported yet: it needs Bob's tool runner and the small brain.");
    }
    let cfg = b.cfg();
    let store = Store::new(Path::new(cfg.get("dataDir").and_then(Value::as_str).unwrap_or("")));
    let now = || js::num(js::now_ms().floor());
    let log = |t: &str| crate::logbook::log(&cfg, "routines", t);
    let clicked = |t: &str| log(&format!("{t} (your click)"));
    let text = |k: &str| js::string(body.get(k));
    let answer = || -> Res<Map<String, Value>> {
        let mut out = Map::new();
        if let Some(name) = body.get("create") {
            let name = if truthy(Some(name)) { js::string(Some(name)) } else { "New routine".into() };
            let r = store.save(&blank_routine(&new_id(), &js::slice(&name, 80)))?;
            let v = view(&store, &r)?;
            clicked(&format!("new routine \"{}\"", s(&v, "name")));
            out.insert("routine".into(), v);
        } else if has("save") {
            let r = store.save(&body["save"])?;
            let v = view(&store, &r)?;
            if v["changedSinceOk"] == true {
                log(&format!("\"{}\" changed, so it needs your OK again before it runs", s(&r, "name")));
            }
            out.insert("routine".into(), v);
        } else if has("bringIn") {
            let raw = parse_bring_in(&body["bringIn"])?;
            let (r, report) = if truthy(raw.get("bobRoutine")) {
                let mut clean = clean_routine(&{
                    let mut m = js::spread(Some(&raw));
                    m.insert("id".into(), json!(new_id()));
                    Value::Object(m)
                })
                .map_err(|e| (400, e))?;
                clean["from"] = json!("file");
                let r = store.save(&clean)?;
                log(&format!("routine \"{}\" brought in from a file (off, needs your OK)", s(&r, "name")));
                (r, Value::Null)
            } else {
                let l = crate::days::local(&b.machine, js::now_ms() as i64);
                let start = if has("start") { text("start") } else { String::new() };
                let (routine, report) = n8n_import::import(&raw, &new_id(), &start, &format!("{}/{}/{}", l.mo + 1, l.d, l.y)).map_err(|e| (400, e))?;
                let r = store.save(&routine)?;
                let todo = report["todo"].as_array().map_or(0, Vec::len);
                log(&format!("n8n workflow \"{}\" brought in: {} of {} steps came across, {todo} to fix (off, needs your OK)", s(&r, "name"), report["kept"], report["steps"]));
                (r, report)
            };
            let v = view(&store, &r)?;
            clicked(&format!("routine brought in: \"{}\"", s(&v, "name")));
            out.insert("routine".into(), v);
            out.insert("report".into(), report);
        } else if has("remove") {
            store.remove(&text("remove"))?;
            clicked("routine removed");
        } else if has("approve") {
            let id = text("approve");
            let r = store.get(&id).ok_or((400, "No such routine.".to_string()))?;
            let v = view(&store, &r)?;
            let problems = v["problems"].as_array().map_or(0, Vec::len);
            if problems > 0 {
                return Err((400, format!("Fix the {} first (the red marks).", if problems == 1 { "problem".to_string() } else { format!("{problems} problems") })));
            }
            let hash = if truthy(body.get("hash")) { text("hash") } else { String::new() };
            if hash != s(&v, "hash") {
                return Err((400, "The routine changed since that card was drawn. Look at it again.".into()));
            }
            let lines: Vec<String> = v["lines"].as_array().map(|l| l.iter().map(|x| s(x, "text")).collect()).unwrap_or_default();
            let at = now();
            store.set_state(
                &id,
                &[
                    ("approved", Some(json!({ "hash": hash, "at": at, "lines": lines }))),
                    ("on", Some(json!(true))),
                    ("paused", None),
                    ("fails", Some(json!(0))),
                    ("seen", None),
                    ("lastUid", None),
                    ("page", None),
                    ("onAt", Some(at)),
                    ("nextDue", None),
                ],
            )?;
            log(&format!("\"{}\" switched on with your OK: {}", s(&r, "name"), js::slice(&lines.join("; "), 300)));
            out.insert("routine".into(), get_view(&store, &id)?.unwrap_or(Value::Null));
        } else if has("id") && body.get("on").is_some() {
            let id = text("id");
            let on = body["on"] == true;
            let v = get_view(&store, &id)?.ok_or((400, "No such routine.".to_string()))?;
            if on && v["approved"] != true {
                return Err((400, "Switching it on needs your OK on its card first (in the Routines editor).".into()));
            }
            if on && v["problems"].as_array().is_some_and(|p| !p.is_empty()) {
                return Err((400, "It has problems to fix first (the red marks in the editor).".into()));
            }
            let mut patch = vec![("on", Some(json!(on)))];
            if on {
                patch.extend([("paused", None), ("fails", Some(json!(0))), ("onAt", Some(now()))]);
            }
            store.set_state(&id, &patch)?;
            log(&format!("\"{}\" switched {}", s(&v, "name"), if on { "on" } else { "off" }));
            out.insert("routine".into(), get_view(&store, &id)?.unwrap_or(Value::Null));
        } else if has("rollback") {
            let r = store.rollback(&text("rollback"), body.get("version"))?;
            let v = view(&store, &r)?;
            let held = if v["approved"] == true { ", which is what you OK'd, so the OK holds" } else { "; it needs your OK again" };
            log(&format!("\"{}\" went back to version {}{held}", s(&r, "name"), js::string(body.get("version"))));
            out.insert("routine".into(), v);
        } else if has("stop") {
            // Nothing runs here before the cut-over.
            out.insert("stopped".into(), json!(false));
        }
        Ok(out)
    };
    match answer().and_then(|out| {
        let mut all = full_view(b, &cfg, &store)?.as_object().cloned().unwrap_or_default();
        all.extend(out);
        Ok(all)
    }) {
        Ok(all) => Reply::ok(Value::Object(all)),
        Err((_, msg)) => Reply::err(400, &msg),
    }
}

/// What bringIn's text is, read as Node reads it; Errs as Node does before it looks at what kind it is.
fn parse_bring_in(text: &Value) -> Res<Value> {
    match text {
        Value::String(t) => {
            if js::len16(t) > n8n_import::MAX_IMPORT {
                return Err((400, "That file is too big to be a routine.".into()));
            }
            serde_json::from_str(t.strip_prefix('\u{feff}').unwrap_or(t))
                .map(|mut v| {
                    js::normalize(&mut v);
                    v
                })
                .map_err(|_| (400, "That file isn't a routine or an n8n workflow (it isn't JSON).".into()))
        }
        v => Ok(v.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(nodes: Value, wires: Value) -> Value {
        clean_routine(&json!({ "id": "t1", "name": "T", "nodes": nodes, "wires": wires })).unwrap()
    }

    #[test]
    fn a_blank_routine_is_clean_and_fine() {
        let b = blank_routine("r1", "New");
        assert_eq!(clean_routine(&b).unwrap(), b);
        assert!(check_routine(&b, Some(&tools_here()), Some(&after_mail())).unwrap().is_empty());
        assert_eq!(approval_lines(&b).unwrap(), vec![json!({ "kind": "start", "text": "Starts: when you press Run now" })]);
    }

    #[test]
    fn cleaning_keeps_known_keys_and_caps_sizes() {
        let c = clean_routine(&json!({ "id": " a-1 ", "name": "   ", "nodes": [{ "id": " n1 ", "kind": "text", "x": 1.5, "y": "x", "f": { "ok": 1, "bad key": 2, "t": null, "o": { "a": 1 }, "l": [1, null, 2] }, "note": 7 }], "wires": [{ "from": "n1" }] })).unwrap();
        assert_eq!(c, json!({ "bobRoutine": 1, "id": "a-1", "name": "New routine", "what": "", "nodes": [{ "id": "n1", "kind": "text", "x": 2, "y": 0, "f": { "ok": 1, "t": "", "o": "[object Object]", "l": "1,,2" }, "note": "7" }], "wires": [{ "from": "n1", "out": "then", "to": "" }] }));
        assert_eq!(clean_routine(&json!({ "id": "a b" })).unwrap_err(), "A routine needs an id of letters, numbers, - or _.");
        assert_eq!(clean_routine(&json!(null)).unwrap_err(), "That isn't a routine.");
    }

    #[test]
    fn the_fingerprint_is_fnv_of_the_graph() {
        let b = blank_routine("r1", "New");
        let text = r#"{"nodes":[{"id":"n1","kind":"trigger.manual","f":{}}],"wires":[]}"#;
        let mut h: u32 = 0x811c9dc5;
        for u in text.encode_utf16() {
            h ^= u32::from(u);
            h = h.wrapping_mul(0x01000193);
        }
        assert_eq!(graph_hash(&b).unwrap(), format!("{h:08x}{:x}", text.len()));
        // Bob's own graphHash of the same routine.
        assert_eq!(graph_hash(&b).unwrap(), "99f84ece41");
        // Where the boxes sit and notes don't count.
        let mut moved = b.clone();
        moved["nodes"][0]["x"] = json!(500);
        moved["nodes"].as_array_mut().unwrap().push(json!({ "id": "n9", "kind": "note", "f": { "text": "hi" } }));
        assert_eq!(graph_hash(&moved).unwrap(), graph_hash(&b).unwrap());
        assert!(graph_hash(&json!({ "nodes": 5 })).is_err());
    }

    #[test]
    fn problems_are_found_in_bobs_order() {
        let x = r(
            json!([
                { "id": "n1", "kind": "trigger.time", "f": { "type": "weekly", "at": "9:00" } },
                { "id": "n2", "kind": "tool", "f": { "tool": "fetch_page", "url": "{{n3.text}}" } },
                { "id": "n3", "kind": "text", "f": { "text": "a" } },
                { "id": "n4", "kind": "nope" },
                { "id": "n5", "kind": "trigger.mail" },
            ]),
            json!([{ "from": "n1", "out": "then", "to": "n2" }, { "from": "n2", "out": "then", "to": "n3" }, { "from": "n3", "out": "then", "to": "n2" }]),
        );
        let p: Vec<String> = check_routine(&x, Some(&tools_here()), Some(&after_mail())).unwrap().iter().map(|p| format!("{}: {}", p["node"].as_str().unwrap(), p["text"].as_str().unwrap())).collect();
        assert_eq!(
            p,
            vec![
                "n4: \"nope\" isn't a node Bob knows.",
                "n5: Only one \"Starts when\" node per routine.",
                "n2: These wires go round in a circle, which would run forever. Use For each to repeat.",
                "n1: Pick the days, like mon, thu.",
                "n2: This routine reads e-mail, and an e-mail can hide orders, so \"Read a web page\" is off in it (the mail lock).",
                "n2: The \"url\" field uses n3, which doesn't always run before this node.",
            ]
        );
    }

    #[test]
    fn object_prototype_names_count_as_found_as_in_node() {
        let x = r(json!([{ "id": "n1", "kind": "trigger.manual" }, { "id": "n2", "kind": "constructor" }]), json!([{ "from": "n1", "out": "then", "to": "n2" }]));
        assert!(check_routine(&x, None, None).unwrap().is_empty());
        let t = r(json!([{ "id": "n1", "kind": "trigger.manual" }, { "id": "n2", "kind": "tool", "f": { "tool": "toString" } }]), json!([{ "from": "n1", "out": "then", "to": "n2" }]));
        assert_eq!(check_routine(&t, Some(&tools_here()), None).unwrap()[0]["text"], "The tool \"undefined\" isn't on this replicant matrix right now.");
        assert_eq!(approval_lines(&t).unwrap_err().0, 500);
        let p = r(json!([{ "id": "n1", "kind": "trigger.manual" }, { "id": "n2", "kind": "text", "f": { "text": "{{n1.valueOf}}" } }]), json!([{ "from": "n1", "out": "then", "to": "n2" }]));
        assert_eq!(check_routine(&p, None, None).unwrap_err().0, 500);
    }

    #[test]
    fn approval_lines_say_what_each_step_does() {
        let x = r(
            json!([
                { "id": "n1", "kind": "trigger.file", "f": { "folder": "/in", "pattern": "*.pdf" } },
                { "id": "n2", "kind": "tool", "f": { "tool": "write_file", "path": "{{n1.path}}", "content": "Got {{n1.name}}" } },
                { "id": "n3", "kind": "out.file", "f": { "name": "log.md", "add": true } },
                { "id": "n4", "kind": "out.tap" },
            ]),
            json!([]),
        );
        assert_eq!(
            approval_lines(&x).unwrap(),
            vec![
                json!({ "kind": "start", "text": "Starts: when a new file like *.pdf turns up in /in" }),
                json!({ "kind": "change", "node": "n2", "text": "Changes: Write a file (path: the path from n1, content: \"Got <name from n1>\")", "data": true }),
                json!({ "kind": "change", "node": "n3", "text": "Saves \"log.md\" in the routine's own folder (adding to it)", "data": false }),
                json!({ "kind": "tell", "node": "n4", "text": "Taps you on the shoulder" }),
            ]
        );
    }
}
