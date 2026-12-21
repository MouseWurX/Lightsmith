// Ask together (together.js, 1.5.42): when a job needs more than one OK, every OK goes on one card, so the person
// sees the whole job before saying yes to any part of it. Two ways: several calls that need an OK in one reply
// (askTogether), or Bob listing the job's steps first with the ask_together tool. What the person allows is kept for
// this job only, one use per step, and only for that exact tool with those exact details; each step still runs its
// own check when Bob gets to it. A step that wasn't on the card, or changed since, gets its own card.

use super::file_tools::Need;
use super::Built;
use crate::js;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// The details that don't change what a step does.
const LOOSE: &[&str] = &["why", "reason", "say"];

fn pathy(k: &str) -> bool {
    matches!(k.to_ascii_lowercase().as_str(), "path" | "paths" | "cwd" | "from" | "to" | "dest" | "folder" | "file" | "window")
}

/// together.js norm: keys sorted, text trimmed, paths compared the Windows way.
fn norm(v: &Value, key: &str) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.iter().map(|x| norm(x, key)).collect()),
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            let mut out = Map::new();
            for k in keys {
                if LOOSE.contains(&k.as_str()) {
                    continue;
                }
                let x = &o[k];
                if x.is_null() || x == &json!("") {
                    continue;
                }
                out.insert(k.clone(), norm(x, k));
            }
            Value::Object(out)
        }
        Value::String(s) => {
            let t = js::trim(s);
            if pathy(key) {
                let t = t.replace('\\', "/");
                json!(t.trim_end_matches('/').to_lowercase())
            } else {
                json!(t)
            }
        }
        other => other.clone(),
    }
}

/// together.js stepKey.
pub fn step_key(name: &str, args: &Value) -> String {
    let a = match args {
        Value::String(s) => serde_json::from_str(s).unwrap_or(json!({})),
        Value::Null => json!({}),
        v => v.clone(),
    };
    format!("{name}|{}", serde_json::to_string(&norm(&a, "")).unwrap_or_default())
}

/// One step on a combined card.
#[derive(Debug, Clone)]
pub struct Item {
    pub n: usize,
    pub key: String,
    pub name: String,
    pub need: Need,
    /// What a Hand's card adds (together.js plain: command, cwd, plan, button).
    pub extra: Value,
    pub say: String,
    /// A step whose check can't pass yet (it depends on an earlier step): why, and the step from its own details.
    pub later: Option<String>,
    pub details: String,
    /// The plan rows ticked for it on the card (keepAnswers rows), None when it was allowed whole.
    pub rows: Option<Vec<String>>,
}

impl Item {
    /// What the card shows for it (the key stays off the card).
    pub fn card(&self) -> Value {
        let mut o = json!({ "n": self.n, "name": self.name });
        if let Some(l) = &self.later {
            o["later"] = json!(l);
            o["text"] = json!(self.need.text);
            o["details"] = json!(self.details);
            return o;
        }
        o["text"] = json!(self.need.text);
        if let Some(d) = &self.need.diff {
            o["diff"] = json!(d);
        }
        for k in ["command", "cwd", "plan", "button"] {
            if let Some(v) = self.extra.get(k).filter(|v| !v.is_null()) {
                o[k] = v.clone();
            }
        }
        o["say"] = json!(self.say);
        o
    }

    fn plan(&self) -> Option<&Vec<Value>> {
        self.extra.get("plan").and_then(Value::as_array)
    }
}

/// A step's check as gather and the real call read it: what the card says, and what a Hand's card adds.
pub type Checked = Result<Option<(Need, Value)>, String>;

/// together.js rowSig over the rows that can go.
fn row_sigs(plan: Option<&Value>) -> String {
    let mut v: Vec<String> = plan
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|r| !js::truthy(r.get("blocked")))
        .map(|r| format!("{}|{}|{}", js::string(r.get("op")), js::string(r.get("from")).to_lowercase(), js::string(r.get("to")).to_lowercase()))
        .collect();
    v.sort();
    v.join("\n")
}

/// together.js sameNeed: the step still does what the card showed.
fn same_need(now: &Need, now_extra: &Value, it: &Item) -> bool {
    let s = |v: &Value, k: &str| v.get(k).map(|x| js::string(Some(x))).unwrap_or_default();
    if s(now_extra, "command") != s(&it.extra, "command") || s(now_extra, "cwd").to_lowercase() != s(&it.extra, "cwd").to_lowercase() {
        return false;
    }
    if now.diff.as_deref().unwrap_or("") != it.need.diff.as_deref().unwrap_or("") {
        return false;
    }
    if now_extra.get("plan").is_some_and(Value::is_array) || it.plan().is_some() {
        return row_sigs(now_extra.get("plan")) == row_sigs(it.extra.get("plan"));
    }
    true
}

/// What this job has been allowed or refused on a combined card, one use per step (ctx.preOk, ctx.preNo), and the
/// groups allowed for the rest of the job (Allow all).
#[derive(Default)]
pub struct Answers {
    pub ok: HashMap<String, Vec<Item>>,
    pub no: HashMap<String, Vec<Item>>,
    pub all: Vec<String>,
    /// A combined card was answered in this job (Node's ctx.preOk exists, even when nothing on it was allowed).
    pub asked: bool,
}

/// takeEarlier's answer for a step at its real call.
pub enum Earlier {
    /// Allowed on the card, with the plan rows ticked (None: all of them).
    Ok(Option<Vec<String>>),
    No,
    Changed,
}

impl Answers {
    pub fn any(&self) -> bool {
        self.asked
    }

    /// together.js takeEarlier.
    pub fn take(&mut self, name: &str, args: &Value, need: &Need, extra: &Value) -> Option<Earlier> {
        let key = step_key(name, args);
        if let Some(no) = self.no.get_mut(&key).filter(|l| !l.is_empty()) {
            no.remove(0);
            return Some(Earlier::No);
        }
        let list = self.ok.get_mut(&key).filter(|l| !l.is_empty())?;
        let it = list.remove(0);
        if it.later.is_some() {
            return Some(Earlier::Ok(None));
        }
        if !same_need(need, extra, &it) {
            return Some(Earlier::Changed);
        }
        Some(Earlier::Ok(if extra.get("plan").is_some_and(Value::is_array) { it.rows.clone() } else { None }))
    }

    /// together.js keepAnswers: each step allowed (whole card allowed, or ticked in `picks` by its number, which may
    /// come as text, with the plan rows ticked for it) or not. A Hand step with a plan and no rows ticked is a no.
    /// The numbers allowed.
    pub fn keep(&mut self, items: &[Item], allow: bool, picks: Option<&[Value]>) -> Vec<usize> {
        self.asked = true;
        let mut ok_ns = Vec::new();
        for it in items {
            let pick = if !allow {
                None
            } else {
                match picks {
                    None => Some(None),
                    Some(p) => p.iter().find(|x| js::number(x.get("n")) == it.n as f64).map(Some),
                }
            };
            let rows: Option<Vec<String>> = pick.flatten().and_then(|p| p.get("rows")).and_then(Value::as_array).map(|a| a.iter().map(|r| js::string(Some(r))).collect());
            let ok = pick.is_some() && !(it.plan().is_some() && rows.as_ref().is_some_and(Vec::is_empty));
            let bag = if ok { &mut self.ok } else { &mut self.no };
            let mut kept = it.clone();
            kept.rows = rows;
            bag.entry(it.key.clone()).or_default().push(kept);
            if ok {
                ok_ns.push(it.n);
            }
        }
        ok_ns
    }
}

/// together.js SHOW: what a step that can't be checked yet shows from its own details.
const SHOW: &[(&str, &str)] = &[
    ("app", "App"), ("tool", "Tool"), ("inputs", "Inputs"), ("cmd", "Program"), ("args", "With"), ("cwd", "In"), ("path", "File"), ("paths", "Files"), ("to", "To"), ("name", "Name"),
    ("window", "Window"), ("action", "Action"), ("text", "Text"), ("keys", "Keys"), ("provider", "Helper"), ("task", "Job"), ("find", "Replace"), ("replace", "With"), ("content", "Content"),
];

/// together.js kindOf: an app control's kind in words.
fn kind_of(args: &Value) -> &'static str {
    let t: String = js::string(args.get("type")).chars().filter(char::is_ascii_alphabetic).collect();
    match t.as_str() {
        "Button" => "Button",
        "MenuItem" => "Menu item",
        "TabItem" => "Tab",
        "CheckBox" => "Check box",
        "ListItem" => "List item",
        "Edit" => "Field",
        "Hyperlink" => "Link",
        _ => "",
    }
}

/// together.js details.
pub fn details(args: &Value) -> String {
    let mut out = Vec::new();
    for (k, plain) in SHOW {
        let label = if *k == "name" && !kind_of(args).is_empty() { kind_of(args) } else { plain };
        let v = match args.get(*k) {
            None | Some(Value::Null) => continue,
            Some(Value::String(s)) if s.is_empty() => continue,
            Some(Value::Array(a)) => a.iter().map(|x| js::string(Some(x))).collect::<Vec<_>>().join(" "),
            Some(o @ Value::Object(_)) => serde_json::to_string(o).unwrap_or_default(),
            Some(x) => js::string(Some(x)),
        };
        let v = if js::len16(&v) > 300 { format!("{}\u{2026}", js::slice(&v, 300)) } else { v };
        out.push(format!("{label}: {v}"));
    }
    out.join("\n")
}

fn cap(t: &str) -> String {
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// together.js describe: a step that can't be checked yet, said in words (capital first).
pub fn describe(name: &str, args: &Value, say: &str) -> String {
    let a = |k: &str| args.get(k).filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v)));
    if name == "app_act" {
        let kind = kind_of(args).to_lowercase();
        let what = a("name").map(|n| format!("the {n}{}", if kind.is_empty() { String::new() } else { format!(" {kind}") })).unwrap_or_default();
        let w = a("window").map(|w| format!(" in {w}")).unwrap_or_default();
        let action = js::string(args.get("action"));
        if action == "click" && !what.is_empty() {
            return format!("Click {what}{w}");
        }
        if action == "type" {
            return format!("Type text{}{w}", if what.is_empty() { String::new() } else { format!(" into {what}") });
        }
        if action == "keys" {
            return format!("Press {}{w}", a("keys").unwrap_or_else(|| "keys".into()));
        }
    }
    if name == "open_app" {
        if let Some(n) = a("name") {
            return format!("Open {n}");
        }
    }
    let said = if say.is_empty() { super::run_tools::summary(name, args).unwrap_or_else(|_| name.to_string()) } else { say.to_string() };
    cap(&said)
}

/// together.js gather: the steps that need an OK, each with its card details. `check` is the step's own check (the
/// tool's, or its Hand's); a step whose check can't pass yet is shown from its own details as a later step.
pub fn gather(steps: &[(String, Value, String)], answers: &Answers, usable: &dyn Fn(&str) -> bool, check: &mut dyn FnMut(&str, &Value) -> Built<Checked>, group_of: &dyn Fn(&str, &Value) -> Option<String>) -> Built<Vec<Item>> {
    let mut items: Vec<Item> = Vec::new();
    for (name, args, say) in steps {
        if !usable(name) {
            continue;
        }
        let key = step_key(name, args);
        if answers.ok.get(&key).is_some_and(|l| !l.is_empty()) {
            continue;
        }
        if group_of(name, args).is_some_and(|g| answers.all.iter().any(|a| *a == g)) {
            continue;
        }
        let say = js::slice(js::trim(say), 200);
        let n = items.len() + 1;
        match check(name, args)? {
            Ok(Some((need, extra))) => items.push(Item { n, key, name: name.clone(), need, extra, say, later: None, details: String::new(), rows: None }),
            Ok(None) => continue,
            Err(e) => {
                let text = describe(name, args, &say);
                items.push(Item { n, key, name: name.clone(), need: Need { text, diff: None }, extra: Value::Null, say, later: Some(js::slice(&e, 300)), details: details(args), rows: None });
            }
        }
    }
    Ok(items)
}

/// The steps of an ask_together call, as gather reads them.
pub fn steps_of(args: &Value) -> Vec<(String, Value, String)> {
    let list = args.get("steps").and_then(Value::as_array).cloned().unwrap_or_default();
    list.iter()
        .take(25)
        .filter(|s| js::truthy(Some(s)))
        .filter_map(|s| {
            let name = s.get("tool").or_else(|| s.get("name")).map(|v| js::string(Some(v))).unwrap_or_default();
            if name == "ask_together" {
                return None;
            }
            let a = s.get("args").or_else(|| s.get("arguments")).cloned().unwrap_or(Value::Null);
            let a = match a {
                Value::String(t) => serde_json::from_str(&t).unwrap_or(json!({})),
                Value::Null => json!({}),
                v => v,
            };
            let say = s.get("say").map(|v| js::string(Some(v))).unwrap_or_default();
            Some((name, a, say))
        })
        .collect()
}

/// The words a combined card shows.
pub const TOGETHER_TEXT: &str = "Here they all are, so you can see the whole job before any of it starts.";

/// ask_together's answer once the card is answered.
pub fn answer_text(items: &[Item], ok_ns: &[usize]) -> String {
    if ok_ns.is_empty() {
        return "The user said no to all of it. Do not do these steps or try another way; say it is fine and ask what to do instead.".into();
    }
    let names = |ok: bool| items.iter().filter(|i| ok_ns.contains(&i.n) == ok).map(|i| format!("{}. {}", i.n, i.need.text)).collect::<Vec<_>>().join("; ");
    let no = items.len() - ok_ns.len();
    let said_no = if no > 0 {
        format!(" Said no to: {}. Skip those and don't try another way. If an allowed step needed one of those (like zipping files that were never copied), don't do it either: tell the user why in one line.", names(false))
    } else {
        String::new()
    };
    format!("Allowed {} of {}: {}.{said_no} Now do the allowed steps, one tool call each, with exactly the same arguments.", ok_ns.len(), items.len(), names(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_ignore_order_case_and_words() {
        let a = step_key("write_file", &json!({ "path": "C:\\Users\\Sam\\A.txt", "content": " hi ", "why": "x" }));
        let b = step_key("write_file", &json!({ "content": "hi", "path": "c:/users/sam/a.txt/" }));
        assert_eq!(a, b);
        assert_eq!(a, "write_file|{\"content\":\"hi\",\"path\":\"c:/users/sam/a.txt\"}");
    }
}
