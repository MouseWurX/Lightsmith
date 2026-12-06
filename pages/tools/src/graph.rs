//! A routine as the editor holds it, and every change the editor can make to it, with no drawing.
//!
//! A routine is `{ bobRoutine, id, name, what, nodes: [{ id, kind, x, y, f }], wires: [{ from, out, to }] }`, kept as
//! JSON so nothing the brain wrote is lost on save. Exec wires (`wires`) say what runs next; data wires are written
//! into a field as `{{node.pin}}`. The node kinds, tools, pin types and what each pin accepts come from the brain's
//! `GET /api/routines` (`nodes`, `tools`, `pins`, `accepts`, `groups`), so the window never keeps its own copy.
use serde_json::{json, Map, Value};

/// The brain's tables for routines, from `GET /api/routines`.
#[derive(Clone, Debug, Default)]
pub struct Tables {
    pub nodes: Map<String, Value>,
    pub tools: Map<String, Value>,
    pub groups: Map<String, Value>,
    pub pins: Map<String, Value>,
    pub accepts: Map<String, Value>,
}

impl Tables {
    pub fn from_view(v: &Value) -> Self {
        let m = |k: &str| v.get(k).and_then(Value::as_object).cloned().unwrap_or_default();
        Tables { nodes: m("nodes"), tools: m("tools"), groups: m("groups"), pins: m("pins"), accepts: m("accepts") }
    }

    pub fn is_empty(&self) -> bool { self.nodes.is_empty() }

    /// The kind's group ("trigger", "logic", "tool", "brain", "output", "note", "todo").
    pub fn group(&self, kind: &str) -> &str { self.nodes.get(kind).and_then(|d| d.get("group")).and_then(Value::as_str).unwrap_or("") }

    pub fn is_trigger(&self, kind: &str) -> bool { self.group(kind) == "trigger" }

    /// Whether anything can run into this kind (triggers and notes take no exec wire in).
    pub fn has_input(&self, kind: &str) -> bool { self.nodes.get(kind).and_then(|d| d.get("input")) != Some(&Value::Bool(false)) }

    /// The exec out pins of a node: "then" unless its kind says otherwise.
    pub fn exec_outs(&self, kind: &str) -> Vec<String> {
        match self.nodes.get(kind).and_then(|d| d.get("exec")).and_then(Value::as_array) {
            Some(a) => a.iter().filter_map(Value::as_str).map(String::from).collect(),
            None => vec!["then".into()],
        }
    }

    /// A node's fields with their pin types, in order (a tool node's come from its tool, after the tool itself).
    pub fn fields_of(&self, n: &Value) -> Vec<(String, String)> {
        let pairs = |m: Option<&Value>| -> Vec<(String, String)> {
            m.and_then(Value::as_object).map(|o| o.iter().map(|(k, t)| (k.clone(), t.as_str().unwrap_or("text").to_string())).collect()).unwrap_or_default()
        };
        if kind(n) == "tool" {
            let mut v = vec![("tool".to_string(), "text".to_string())];
            v.extend(pairs(self.tools.get(field_str(n, "tool")).and_then(|t| t.get("fields"))));
            return v;
        }
        pairs(self.nodes.get(kind(n)).and_then(|d| d.get("fields")))
    }

    /// A node's data out pins with their types.
    pub fn outs_of(&self, n: &Value) -> Vec<(String, String)> {
        let pairs = |m: Option<&Value>| -> Vec<(String, String)> {
            m.and_then(Value::as_object).map(|o| o.iter().map(|(k, t)| (k.clone(), t.as_str().unwrap_or("text").to_string())).collect()).unwrap_or_default()
        };
        if kind(n) == "tool" {
            let mut v = match self.tools.get(field_str(n, "tool")).and_then(|t| t.get("out")) {
                Some(o) => pairs(Some(o)),
                None => vec![("text".into(), "text".into())],
            };
            for (k, t) in [("result", "text"), ("ok", "yesno")] {
                if !v.iter().any(|(x, _)| x == k) {
                    v.push((k.into(), t.into()));
                }
            }
            return v;
        }
        pairs(self.nodes.get(kind(n)).and_then(|d| d.get("out")))
    }

    /// Whether a field of type `field` takes a pin of type `pin` (text takes most things; a list takes only a list).
    pub fn accepts(&self, field: &str, pin: &str) -> bool {
        let list = self.accepts.get(field).or_else(|| self.accepts.get("text")).and_then(Value::as_array);
        match list {
            Some(l) => l.iter().any(|x| x.as_str() == Some(pin)),
            None => field == pin,
        }
    }

    /// The colour of a pin type or a group, as "#rrggbb".
    pub fn pin_colour(&self, t: &str) -> &str { self.pins.get(t).and_then(|p| p.get("colour")).and_then(Value::as_str).unwrap_or("#9a9a9a") }
    pub fn group_colour(&self, kind: &str) -> &str { self.groups.get(self.group(kind)).and_then(|g| g.get("colour")).and_then(Value::as_str).unwrap_or("#555555") }

    /// The kinds a person can add, grouped in the brain's order: (group label, [(kind, label)]).
    pub fn palette(&self) -> Vec<(String, Vec<(String, String)>)> {
        let mut out: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for (g, gd) in &self.groups {
            let items: Vec<(String, String)> = self.nodes.iter()
                .filter(|(_, d)| d.get("group").and_then(Value::as_str) == Some(g.as_str()) && d.get("hidden") != Some(&Value::Bool(true)))
                .map(|(k, _)| (k.clone(), kind_label(self, k).to_string()))
                .collect();
            if !items.is_empty() {
                out.push((group_label(g, gd.get("label").and_then(Value::as_str).unwrap_or(g)).to_string(), items));
            }
        }
        out
    }
}

pub fn kind(n: &Value) -> &str { n.get("kind").and_then(Value::as_str).unwrap_or("") }
pub fn id(n: &Value) -> &str { n.get("id").and_then(Value::as_str).unwrap_or("") }
pub fn field_str<'a>(n: &'a Value, k: &str) -> &'a str { n.get("f").and_then(|f| f.get(k)).and_then(Value::as_str).unwrap_or("") }

/// A field's value as the text box shows it.
pub fn field_text(n: &Value, k: &str) -> String {
    match n.get("f").and_then(|f| f.get(k)) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "true".into() } else { "false".into() },
        Some(Value::Array(a)) => a.iter().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect::<Vec<_>>().join(", "),
        Some(v) => v.to_string(),
    }
}

/// First letter up ("stopped" to "Stopped").
pub fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// The app's name for a box kind. The brain's tables carry Bob's own words; these are Lightsmith's.
pub fn kind_label<'a>(t: &'a Tables, k: &'a str) -> &'a str {
    match k {
        "trigger.manual" => "Manual start",
        "trigger.time" => "Schedule",
        "trigger.file" => "New file in folder",
        "trigger.mail" => "New email",
        "trigger.page" => "Web page changes",
        "if" => "If",
        "forEach" => "For each",
        "text" => "Text",
        "lines" => "Split into lines",
        "wait" => "Wait",
        "stop" => "Stop",
        "tool" => "Tool",
        "brain" => "Ask the model",
        "out.file" => "Save to file",
        "out.made" => "Add to Files",
        "out.notice" => "Post to notice board",
        "out.tap" => "Send notification",
        "out.chat" => "Post in Routines chat",
        "note" => "Comment",
        "todo" => "Needs replacing",
        _ => t.nodes.get(k).and_then(|d| d.get("label")).and_then(Value::as_str).unwrap_or(k),
    }
}

/// The app's name for a group of box kinds.
pub fn group_label<'a>(g: &str, fallback: &'a str) -> &'a str {
    match g {
        "trigger" => "Triggers",
        "logic" => "Logic",
        "tool" => "Tools",
        "brain" => "Model",
        "output" => "Results",
        "note" => "Comments",
        "todo" => "Needs replacing",
        _ => fallback,
    }
}

/// The app's name for a routine tool.
pub fn tool_label<'a>(t: &'a Tables, name: &'a str) -> &'a str {
    match name {
        "run_recipe" => "Run a saved command",
        "read_email" => "Read email",
        "notice_board" => "Notice board",
        _ => t.tools.get(name).and_then(|x| x.get("label")).and_then(Value::as_str).unwrap_or(name),
    }
}

/// What a box shows as its title: the tool's name for a tool box.
pub fn node_title(t: &Tables, n: &Value) -> String {
    if kind(n) == "tool" && !field_str(n, "tool").is_empty() {
        return tool_label(t, field_str(n, "tool")).to_string();
    }
    kind_label(t, kind(n)).to_string()
}

/// A `{{node.pin}}` reference found in a field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ref { pub node: String, pub pin: String }

fn ident(s: &str) -> bool { !s.is_empty() && s.len() <= 40 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') }

/// Every `{{node.pin}}` in a field's text, as Bob's REF finds them.
pub fn refs_in(v: &str) -> Vec<Ref> {
    let mut out = Vec::new();
    let mut rest = v;
    while let Some(a) = rest.find("{{") {
        let after = &rest[a + 2..];
        let Some(b) = after.find("}}") else { break };
        let inner = after[..b].trim();
        if let Some((n, p)) = inner.split_once('.') {
            if ident(n) && !p.is_empty() && p.len() <= 40 && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                out.push(Ref { node: n.into(), pin: p.into() });
            }
        }
        rest = &after[b + 2..];
    }
    out
}

/// The routine's nodes and wires, as arrays (made if missing).
fn nodes_mut(r: &mut Value) -> &mut Vec<Value> {
    if !r["nodes"].is_array() {
        r["nodes"] = json!([]);
    }
    r["nodes"].as_array_mut().unwrap()
}
fn wires_mut(r: &mut Value) -> &mut Vec<Value> {
    if !r["wires"].is_array() {
        r["wires"] = json!([]);
    }
    r["wires"].as_array_mut().unwrap()
}
pub fn nodes(r: &Value) -> &[Value] { r.get("nodes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) }
pub fn wires(r: &Value) -> &[Value] { r.get("wires").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) }
pub fn node<'a>(r: &'a Value, nid: &str) -> Option<&'a Value> { nodes(r).iter().find(|n| id(n) == nid) }
fn node_mut<'a>(r: &'a mut Value, nid: &str) -> Option<&'a mut Value> { nodes_mut(r).iter_mut().find(|n| id(n) == nid) }

/// What the editor saves: the routine without the brain's view fields (OK, problems, runs), as Bob's `strip` keeps it.
pub fn strip(v: &Value) -> Value {
    let mut o = Map::new();
    o.insert("bobRoutine".into(), v.get("bobRoutine").cloned().unwrap_or(json!(1)));
    for k in ["id", "name"] {
        o.insert(k.into(), v.get(k).cloned().unwrap_or(json!("")));
    }
    o.insert("what".into(), v.get("what").cloned().filter(|x| !x.is_null()).unwrap_or(json!("")));
    let ns: Vec<Value> = nodes(v).iter().map(|n| {
        let mut m = Map::new();
        for k in ["id", "kind", "x", "y"] {
            m.insert(k.into(), n.get(k).cloned().unwrap_or(json!(0)));
        }
        m.insert("f".into(), n.get("f").cloned().filter(Value::is_object).unwrap_or(json!({})));
        if let Some(note) = n.get("note").filter(|x| !x.is_null() && *x != "") {
            m.insert("note".into(), note.clone());
        }
        Value::Object(m)
    }).collect();
    o.insert("nodes".into(), Value::Array(ns));
    o.insert("wires".into(), Value::Array(wires(v).to_vec()));
    if let Some(f) = v.get("from").filter(|x| !x.is_null()) {
        o.insert("from".into(), f.clone());
    }
    Value::Object(o)
}

/// The first free id of the form n1, n2, ...
pub fn new_id(r: &Value) -> String {
    let mut i = 1;
    while nodes(r).iter().any(|n| id(n) == format!("n{i}")) {
        i += 1;
    }
    format!("n{i}")
}

/// What adding a box did, for the page to say.
#[derive(Debug, PartialEq, Eq)]
pub enum Added { Plain(String), ReplacedTrigger { id: String, old: String } }

/// Adds a box of `kind` at (x, y) with its starting fields. A trigger takes the place of the old one (a routine has
/// one), keeping its wires. With `after` (node, out pin), the new box is wired in from that pin.
pub fn add_node(t: &Tables, r: &mut Value, k: &str, x: f32, y: f32, after: Option<(&str, &str)>) -> Added {
    let nid = new_id(r);
    let mut f = Map::new();
    match k {
        "trigger.time" => { f.insert("type".into(), json!("daily")); f.insert("at".into(), json!("09:00")); }
        "if" => { f.insert("test".into(), json!("contains")); }
        "brain" => { f.insert("answer".into(), json!("text")); }
        _ => {}
    }
    let n = json!({ "id": nid, "kind": k, "x": (x / 10.0).round() * 10.0, "y": (y / 10.0).round() * 10.0, "f": f });
    let mut out = Added::Plain(nid.clone());
    if t.is_trigger(k) {
        if let Some(old) = nodes(r).iter().find(|x| t.is_trigger(kind(x))).map(|x| id(x).to_string()) {
            for w in wires_mut(r).iter_mut() {
                if w["from"] == json!(old) {
                    w["from"] = json!(nid);
                }
            }
            nodes_mut(r).retain(|x| id(x) != old);
            out = Added::ReplacedTrigger { id: nid.clone(), old };
        }
    }
    if let Some((from, pin)) = after {
        wires_mut(r).retain(|w| !(w["from"] == json!(from) && w["out"] == json!(pin)));
        if t.has_input(k) {
            wires_mut(r).push(json!({ "from": from, "out": pin, "to": nid }));
        }
    }
    nodes_mut(r).push(n);
    out
}

/// Copies a box (its fields, not its wires) a little below and to the right. Returns the new id.
pub fn duplicate(r: &mut Value, nid: &str) -> Option<String> {
    let src = node(r, nid)?.clone();
    let new = new_id(r);
    let mut n = src;
    n["id"] = json!(new);
    n["x"] = json!(n["x"].as_f64().unwrap_or(0.0) + 40.0);
    n["y"] = json!(n["y"].as_f64().unwrap_or(0.0) + 40.0);
    nodes_mut(r).push(n);
    Some(new)
}

/// Removes a box, its exec wires, and every data reference to it.
pub fn remove_node(r: &mut Value, nid: &str) {
    nodes_mut(r).retain(|n| id(n) != nid);
    wires_mut(r).retain(|w| w["from"] != json!(nid) && w["to"] != json!(nid));
    let pat = |pin: &str| format!("{{{{{nid}.{pin}}}}}");
    for n in nodes_mut(r).iter_mut() {
        if let Some(f) = n.get_mut("f").and_then(Value::as_object_mut) {
            for v in f.values_mut() {
                if let Value::String(s) = v {
                    for rf in refs_in(s).into_iter().filter(|x| x.node == nid) {
                        *s = s.replace(&pat(&rf.pin), "").trim().to_string();
                    }
                }
            }
        }
    }
}

/// Why a wire can't be made, in the app's words.
pub fn exec_refusal(t: &Tables, r: &Value, from: &str, to: &str) -> Option<&'static str> {
    if from == to {
        return Some("A step can't be wired to itself.");
    }
    match node(r, to) {
        Some(n) if !t.has_input(kind(n)) => Some("Nothing can run into a trigger or a comment."),
        None => Some("That step no longer exists."),
        _ => None,
    }
}

/// Wires `from`'s `out` pin to `to` (one wire per out pin: the old one goes). Err says why not.
pub fn wire_exec(t: &Tables, r: &mut Value, from: &str, out: &str, to: &str) -> Result<(), &'static str> {
    if let Some(why) = exec_refusal(t, r, from, to) {
        return Err(why);
    }
    wires_mut(r).retain(|w| !(w["from"] == json!(from) && w["out"] == json!(out)));
    wires_mut(r).push(json!({ "from": from, "out": out, "to": to }));
    Ok(())
}

/// Removes the exec wire leaving `from`'s `out` pin.
pub fn unwire_exec(r: &mut Value, from: &str, out: &str) {
    wires_mut(r).retain(|w| !(w["from"] == json!(from) && w["out"] == json!(out)));
}

/// Feeds `src`'s `pin` (of type `pin_t`) into `dst`'s `field` (of type `field_t`): the field becomes `{{src.pin}}`.
pub fn wire_data(t: &Tables, r: &mut Value, src: &str, pin: &str, pin_t: &str, dst: &str, field: &str, field_t: &str) -> Result<(), String> {
    if src == dst {
        return Err("A step can't feed itself.".into());
    }
    if !t.accepts(field_t, pin_t) {
        let name = |x: &str| t.pins.get(x).and_then(|p| p.get("label")).and_then(Value::as_str).unwrap_or(x).to_lowercase();
        return Err(format!("That field takes {}, not {}. Wires join pins of a matching colour.", name(field_t), name(pin_t)));
    }
    set_field(r, dst, field, json!(format!("{{{{{src}.{pin}}}}}")));
    Ok(())
}

/// Takes one `{{src.pin}}` out of a field.
pub fn unwire_data(r: &mut Value, dst: &str, field: &str, src: &str, pin: &str) {
    if let Some(n) = node_mut(r, dst) {
        if let Some(Value::String(s)) = n.get_mut("f").and_then(|f| f.get_mut(field)) {
            *s = s.replace(&format!("{{{{{src}.{pin}}}}}"), "").trim().to_string();
        }
    }
}

/// Sets one field of one box.
pub fn set_field(r: &mut Value, nid: &str, field: &str, v: Value) {
    if let Some(n) = node_mut(r, nid) {
        if !n["f"].is_object() {
            n["f"] = json!({});
        }
        n["f"][field] = v;
    }
}

/// Moves a box to (x, y), snapped to the 10-unit grid.
pub fn move_node(r: &mut Value, nid: &str, x: f32, y: f32) {
    if let Some(n) = node_mut(r, nid) {
        n["x"] = json!((x / 10.0).round() * 10.0);
        n["y"] = json!((y / 10.0).round() * 10.0);
    }
}

/// Does `a` always run before `b` (every way from the trigger to b passes a)? Bob's runsBefore.
pub fn runs_before(t: &Tables, r: &Value, a: &str, b: &str) -> bool {
    let Some(trig) = nodes(r).iter().find(|n| t.is_trigger(kind(n))) else { return false };
    if a == id(trig) {
        return true;
    }
    let mut seen = std::collections::HashSet::from([a.to_string()]);
    let mut stack = vec![id(trig).to_string()];
    while let Some(x) = stack.pop() {
        if x == b {
            return false;
        }
        if !seen.insert(x.clone()) {
            continue;
        }
        for w in wires(r).iter().filter(|w| w["from"] == json!(x)) {
            stack.push(w["to"].as_str().unwrap_or("").to_string());
        }
    }
    true
}

/// Is `b` among the steps a For each's "each" pin runs?
pub fn inside_each(r: &Value, each: &str, b: &str) -> bool {
    let Some(start) = wires(r).iter().find(|w| w["from"] == json!(each) && w["out"] == "each").and_then(|w| w["to"].as_str()) else { return false };
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![start.to_string()];
    while let Some(x) = stack.pop() {
        if x == b {
            return true;
        }
        if x == each || !seen.insert(x.clone()) {
            continue;
        }
        for w in wires(r).iter().filter(|w| w["from"] == json!(x)) {
            stack.push(w["to"].as_str().unwrap_or("").to_string());
        }
    }
    false
}

/// The values a box can use: every out pin of every box that always runs before it, as `(reference, label, type)`.
pub fn values_for(t: &Tables, r: &Value, nid: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for x in nodes(r).iter().filter(|x| id(x) != nid) {
        let xid = id(x);
        let each = kind(x) == "forEach" && inside_each(r, xid, nid);
        if !(runs_before(t, r, xid, nid) || each) {
            continue;
        }
        for (pin, ty) in t.outs_of(x) {
            if kind(x) == "forEach" && !each && (pin == "item" || pin == "index") {
                continue;
            }
            out.push((format!("{{{{{xid}.{pin}}}}}"), format!("{} {}.{pin}", node_title(t, x), xid), ty));
        }
    }
    out
}

/// The box's place on the grid.
pub fn pos(n: &Value) -> (f32, f32) { (n["x"].as_f64().unwrap_or(0.0) as f32, n["y"].as_f64().unwrap_or(0.0) as f32) }

/// A field's starting text when empty, as Bob's hint gives it.
pub fn placeholder(n: &Value, k: &str) -> &'static str {
    match k {
        "at" => "09:00",
        "date" => "2026-12-01",
        "days" => "mon, thu",
        "folder" => "Folder path",
        "pattern" => "*.pdf",
        "url" => "https://",
        "find" => "Price",
        "name" => "report.md",
        "path" => "File path",
        "question" => "Does this need my attention today?",
        "with" => "Words to look for",
        "action" if field_str(n, "tool") == "notice_board" => "add",
        _ => "",
    }
}

/// The fixed choices for a field, when it has them: (value, label).
pub fn choices(n: &Value, k: &str) -> Option<&'static [(&'static str, &'static str)]> {
    match (kind(n), k) {
        ("trigger.time", "type") => Some(&[("once", "Once"), ("daily", "Every day"), ("weekly", "Some days of the week"), ("interval", "Every few minutes")]),
        ("if", "test") => Some(&[("contains", "contains"), ("equals", "equals"), ("empty", "is empty"), ("notEmpty", "is not empty"), ("yes", "is yes"), ("more", "is more than"), ("less", "is less than")]),
        ("brain", "answer") => Some(&[("text", "Text"), ("yesno", "Yes or no")]),
        _ => None,
    }
}

/// The box's step state in a run: "ran", "failed" or "active".
pub fn run_states(run: &Value) -> std::collections::HashMap<String, &'static str> {
    let mut m = std::collections::HashMap::new();
    for s in run.get("steps").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        if let Some(nid) = s.get("node").and_then(Value::as_str) {
            m.insert(nid.to_string(), if s["ok"] == true { "ran" } else { "failed" });
        }
    }
    if let Some(f) = run.get("failedAt").and_then(Value::as_str) {
        m.insert(f.to_string(), "failed");
    }
    if run["status"] == "running" {
        if let Some(a) = run.get("at").and_then(Value::as_str) {
            m.insert(a.to_string(), "active");
        }
    }
    m
}

/// Whether the text looks like an n8n workflow (`nodes` and `connections`, or wrapped in `workflow`) rather than a
/// routine saved from Lightsmith or Bob.
pub fn looks_like_n8n(text: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return false };
    let w = if v.get("workflow").is_some() { &v["workflow"] } else { &v };
    w.get("nodes").is_some_and(Value::is_array) && w.get("connections").is_some() && v.get("bobRoutine").is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables() -> Tables {
        Tables::from_view(&serde_json::from_str::<Value>(include_str!("../../../brain/data/routine-tables.json")).unwrap())
    }

    fn routine() -> Value {
        json!({ "bobRoutine": 1, "id": "r1", "name": "Bank", "what": "", "nodes": [
            { "id": "n1", "kind": "trigger.time", "x": 40, "y": 80, "f": { "type": "daily", "at": "08:00" } },
            { "id": "n2", "kind": "tool", "x": 320, "y": 60, "f": { "tool": "read_file", "path": "bank.txt" } },
            { "id": "n3", "kind": "brain", "x": 620, "y": 40, "f": { "question": "Sum it up.", "input": "{{n2.text}}", "answer": "text" } },
            { "id": "n4", "kind": "out.file", "x": 920, "y": 40, "f": { "name": "summary.md", "text": "# Bank\n{{n3.answer}} and {{n2.ok}}" } } ],
          "wires": [ { "from": "n1", "out": "then", "to": "n2" }, { "from": "n2", "out": "then", "to": "n3" }, { "from": "n3", "out": "then", "to": "n4" } ],
          "approved": true, "problems": [], "hash": "abc" })
    }

    #[test]
    fn references_are_found_as_bob_finds_them() {
        assert_eq!(refs_in("a {{n2.text}} b {{ n3.answer }}"), vec![Ref { node: "n2".into(), pin: "text".into() }, Ref { node: "n3".into(), pin: "answer".into() }]);
        assert!(refs_in("{{n2}} {{.x}} {{n 2.x}}").is_empty());
    }

    #[test]
    fn a_tool_box_has_its_tools_fields_and_outputs() {
        let t = tables();
        let r = routine();
        let n2 = node(&r, "n2").unwrap();
        assert_eq!(t.fields_of(n2), vec![("tool".into(), "text".into()), ("path".into(), "file".into())]);
        let outs: Vec<String> = t.outs_of(n2).into_iter().map(|x| x.0).collect();
        assert_eq!(outs, vec!["text", "result", "ok"]);
        assert_eq!(t.exec_outs("tool"), vec!["then", "failed"]);
        assert_eq!(t.exec_outs("text"), vec!["then"]);
        assert!(t.exec_outs("note").is_empty());
        assert!(!t.has_input("trigger.time") && t.has_input("if"));
    }

    #[test]
    fn strip_keeps_only_the_routine() {
        let s = strip(&routine());
        assert!(s.get("approved").is_none() && s.get("hash").is_none());
        assert_eq!(nodes(&s).len(), 4);
        assert_eq!(s["bobRoutine"], 1);
    }

    #[test]
    fn a_second_trigger_takes_the_first_ones_place() {
        let t = tables();
        let mut r = strip(&routine());
        let got = add_node(&t, &mut r, "trigger.manual", 0.0, 0.0, None);
        assert_eq!(got, Added::ReplacedTrigger { id: "n5".into(), old: "n1".into() });
        assert!(node(&r, "n1").is_none());
        assert_eq!(wires(&r)[0]["from"], "n5");
    }

    #[test]
    fn a_box_added_from_a_pin_is_wired_in() {
        let t = tables();
        let mut r = strip(&routine());
        add_node(&t, &mut r, "wait", 1004.0, 46.0, Some(("n4", "then")));
        let n5 = node(&r, "n5").unwrap();
        assert_eq!((n5["x"].as_f64(), n5["y"].as_f64()), (Some(1000.0), Some(50.0)));
        assert!(wires(&r).iter().any(|w| w["from"] == "n4" && w["to"] == "n5"));
    }

    #[test]
    fn exec_wires_replace_the_old_one_and_refuse_bad_targets() {
        let t = tables();
        let mut r = strip(&routine());
        assert!(wire_exec(&t, &mut r, "n2", "then", "n4").is_ok());
        assert_eq!(wires(&r).iter().filter(|w| w["from"] == "n2" && w["out"] == "then").count(), 1);
        assert!(wire_exec(&t, &mut r, "n2", "then", "n2").is_err());
        assert!(wire_exec(&t, &mut r, "n2", "failed", "n1").is_err());
        unwire_exec(&mut r, "n2", "then");
        assert!(!wires(&r).iter().any(|w| w["from"] == "n2"));
    }

    #[test]
    fn data_wires_check_the_pin_colours() {
        let t = tables();
        let mut r = strip(&routine());
        assert!(wire_data(&t, &mut r, "n2", "text", "text", "n4", "text", "text").is_ok());
        assert_eq!(field_str(node(&r, "n4").unwrap(), "text"), "{{n2.text}}");
        let e = wire_data(&t, &mut r, "n2", "text", "text", "n4", "add", "yesno").unwrap_err();
        assert!(e.contains("matching colour"), "{e}");
        unwire_data(&mut r, "n4", "text", "n2", "text");
        assert_eq!(field_str(node(&r, "n4").unwrap(), "text"), "");
    }

    #[test]
    fn removing_a_box_takes_its_wires_and_references() {
        let mut r = strip(&routine());
        remove_node(&mut r, "n2");
        assert!(node(&r, "n2").is_none());
        assert_eq!(wires(&r).len(), 1);
        assert_eq!(field_str(node(&r, "n3").unwrap(), "input"), "");
        assert_eq!(field_str(node(&r, "n4").unwrap(), "text"), "# Bank\n{{n3.answer}} and");
    }

    #[test]
    fn values_come_only_from_steps_that_always_ran_first() {
        let t = tables();
        let r = strip(&routine());
        let v: Vec<String> = values_for(&t, &r, "n3").into_iter().map(|x| x.0).collect();
        assert!(v.contains(&"{{n2.text}}".to_string()) && v.contains(&"{{n1.at}}".to_string()));
        assert!(!v.iter().any(|x| x.starts_with("{{n4.")));
    }

    #[test]
    fn duplicate_moves_the_copy() {
        let mut r = strip(&routine());
        let n = duplicate(&mut r, "n3").unwrap();
        assert_eq!(n, "n5");
        assert_eq!(pos(node(&r, "n5").unwrap()), (660.0, 80.0));
    }

    #[test]
    fn labels_are_the_apps_own() {
        let t = tables();
        assert_eq!(kind_label(&t, "brain"), "Ask the model");
        assert_eq!(tool_label(&t, "read_file"), "Read a file");
        assert_eq!(tool_label(&t, "run_recipe"), "Run a saved command");
        let p = t.palette();
        assert_eq!(p[0].0, "Triggers");
        assert!(!p.iter().any(|(_, items)| items.iter().any(|(k, _)| k == "todo")));
    }

    #[test]
    fn n8n_files_are_told_from_saved_routines() {
        assert!(looks_like_n8n(r#"{"nodes": [], "connections": {}}"#));
        assert!(looks_like_n8n(r#"{"workflow": {"nodes": [], "connections": {}}}"#));
        assert!(!looks_like_n8n(r#"{"bobRoutine": 1, "nodes": [], "wires": []}"#));
        assert!(!looks_like_n8n("not json"));
    }

    #[test]
    fn run_states_mark_each_box() {
        let s = run_states(&json!({ "status": "failed", "steps": [{ "node": "n1", "ok": true }], "failedAt": "n3" }));
        assert_eq!(s.get("n1"), Some(&"ran"));
        assert_eq!(s.get("n3"), Some(&"failed"));
    }
}
