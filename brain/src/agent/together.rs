// Ask together (together.js, 1.5.42): when a job needs more than one OK, every OK goes on one card, so the person
// sees the whole job before saying yes to any part of it. Two ways: several calls that need an OK in one reply
// (askTogether), or Bob listing the job's steps first with the ask_together tool. What the person allows is kept for
// this job only, one use per step, and only for that exact tool with those exact details; each step still runs its
// own check when Bob gets to it. A step that wasn't on the card, or changed since, gets its own card.

use super::file_tools::{self, Need};
use super::{unsupported, Built, Env};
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
    pub say: String,
}

impl Item {
    /// What the card shows for it (the key stays off the card).
    pub fn card(&self) -> Value {
        let mut o = json!({ "n": self.n, "name": self.name, "text": self.need.text });
        if let Some(d) = &self.need.diff {
            o["diff"] = json!(d);
        }
        o["say"] = json!(self.say);
        o
    }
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
    Ok,
    No,
    Changed,
}

impl Answers {
    pub fn any(&self) -> bool {
        self.asked
    }

    /// together.js takeEarlier.
    pub fn take(&mut self, name: &str, args: &Value, need: &Need) -> Option<Earlier> {
        let key = step_key(name, args);
        if let Some(no) = self.no.get_mut(&key).filter(|l| !l.is_empty()) {
            no.remove(0);
            return Some(Earlier::No);
        }
        let list = self.ok.get_mut(&key).filter(|l| !l.is_empty())?;
        let it = list.remove(0);
        if it.need.diff.as_deref().unwrap_or("") != need.diff.as_deref().unwrap_or("") {
            return Some(Earlier::Changed);
        }
        Some(Earlier::Ok)
    }

    /// together.js keepAnswers for a card answered Allow (every step) or Deny (none). Returns how many were allowed.
    /// keepAnswers: each step allowed (whole card allowed, or ticked in `picks` by its number, which may come as
    /// text) or not. The numbers allowed. Plan rows on a step aren't ported, so a ticked step is allowed whole.
    pub fn keep(&mut self, items: &[Item], allow: bool, picks: Option<&[Value]>) -> Vec<usize> {
        self.asked = true;
        let mut ok_ns = Vec::new();
        for it in items {
            let ok = allow && picks.is_none_or(|p| p.iter().any(|x| js::number(x.get("n")) == it.n as f64));
            let bag = if ok { &mut self.ok } else { &mut self.no };
            bag.entry(it.key.clone()).or_default().push(it.clone());
            if ok {
                ok_ns.push(it.n);
            }
        }
        ok_ns
    }
}

/// together.js gather: the steps that need an OK, each with its card details. A step whose check can't run yet is
/// refused by name (its "later" form isn't ported).
pub fn gather(env: &Env, steps: &[(String, Value, String)], answers: &Answers, usable: &dyn Fn(&str) -> bool) -> Built<Vec<Item>> {
    let mut items: Vec<Item> = Vec::new();
    for (name, args, say) in steps {
        if matches!(name.as_str(), "run_command" | "run_recipe") {
            return unsupported("a command on a combined card (together.js lists run_command with its exact command)");
        }
        if matches!(name.as_str(), "file_hands" | "undo_files") {
            return unsupported("a file job on a combined card (together.js lists its plan rows)");
        }
        if matches!(name.as_str(), "convert_file" | "office_make" | "office_edit") {
            return unsupported("an Office job on a combined card (together.js lists its plan rows)");
        }
        if !file_tools::has_check(name) || !usable(name) {
            continue;
        }
        let key = step_key(name, args);
        if answers.ok.get(&key).is_some_and(|l| !l.is_empty()) {
            continue;
        }
        if file_tools::approval_group(name).is_some_and(|g| answers.all.iter().any(|a| a == g)) {
            continue;
        }
        let need = match file_tools::check(env, name, args)? {
            Ok(Some(n)) => n,
            Ok(None) => continue,
            Err(_) => return unsupported("a step on a combined card whose check can't pass yet (together.js shows it as a later step)"),
        };
        items.push(Item { n: items.len() + 1, key, name: name.clone(), need, say: js::slice(js::trim(say), 200) });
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
