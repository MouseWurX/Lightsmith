//! Walk me through (Bob's walk.js, Dec 10 2026; the shape is from Matt Pocock's wizard skill, MIT,
//! github.com/mattpocock/skills): the steps of a job only a person can do (a sign-in, a key from a website, a BIOS
//! setting), shown one at a time on a card in the chat, with Open, a box for a value, Run or Copy for a command, Back,
//! Done and Stop.
//!
//! A key never reaches the model: a step with `secret` saves what is pasted straight into the locked store
//! (POST /api/walk-key), and the model hears only that it was saved.

use super::jsre;
use crate::js;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const MAX_STEPS: usize = 12;
/// Getting a key from a website can take a while.
pub const WAIT: std::time::Duration = std::time::Duration::from_secs(60 * 60);
const MAX_KEY: usize = 8192;

/// The toolbox group the tool comes in (more-tools.js): its words, and what it is for.
pub const GROUP: &str = "walk";
pub const GROUP_WHAT: &str = "a card for steps only a person can do (sign in, a key, BIOS)";
pub const GROUP_WORDS: &str = r"\b(walk (?:me|us) through|step by step|set ?up|setup|install\w*|configure|sign (?:me )?(?:in|up)|log ?in|account|api key|keys?|tokens?|passwords?|credentials?|bios|uefi|admin\w*|permission|enable|turn on|connect|link (?:my|the)|subscribe|register)\b";
pub const TOOL: &str = "walk_me_through";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Step {
    pub n: usize,
    title: String,
    todo: String,
    url: String,
    ask: String,
    secret: String,
    last: bool,
    run: String,
    cwd: String,
}

/// A card's steps, and what was saved and run from it so far.
#[derive(Debug, Clone, Default)]
pub struct Walk {
    pub title: String,
    pub steps: Vec<Step>,
    saved: BTreeSet<String>,
    runs: BTreeMap<usize, String>,
}

fn line(v: Option<&Value>, n: usize) -> String {
    js::slice(js::squash_space(&js::string_or_empty(v)).trim(), n)
}

/// Only a web page or a Windows settings page opens from the card.
fn ok_url(v: Option<&Value>) -> String {
    let u = js::string_or_empty(v).trim().to_string();
    let web = jsre::test(r"^https?:\/\/[^\s\/?#]+\S*$", "i", &u);
    if web || jsre::test(r"^ms-settings:[\w:&=?%.-]*$", "i", &u) { u } else { String::new() }
}

/// What the model sent, made safe for the card.
pub fn clean(args: &Value) -> Result<Walk, String> {
    let given: Vec<Value> = match args.get("steps") {
        Some(Value::Array(a)) => a.clone(),
        Some(v) if js::truthy(Some(v)) => vec![v.clone()],
        _ => Vec::new(),
    };
    let steps: Vec<Step> = given
        .iter()
        .take(MAX_STEPS)
        .map(|s| if s.is_string() { json!({ "do": s }) } else { s.clone() })
        .enumerate()
        .map(|(i, s)| {
            let secret = js::string_or_empty(s.get("secret")).trim().to_uppercase();
            let secret = if jsre::test(r"^[A-Z][A-Z0-9_]{2,63}$", "", &secret) { secret } else { String::new() };
            let title = line(s.get("title"), 80);
            let ask = line(s.get("ask"), 120);
            Step {
                n: i + 1,
                title: if title.is_empty() { format!("Step {}", i + 1) } else { title },
                todo: js::slice(js::string_or_empty(s.get("do").or_else(|| s.get("text"))).trim(), 1200),
                url: ok_url(s.get("url")),
                ask: if ask.is_empty() && !secret.is_empty() { format!("Paste {secret} here") } else { ask },
                secret,
                last: s.get("final") == Some(&Value::Bool(true)),
                run: js::slice(js::string_or_empty(s.get("run")).trim(), 4000),
                cwd: line(s.get("cwd"), 400),
            }
        })
        .filter(|s| !s.todo.is_empty())
        .enumerate()
        .map(|(i, s)| Step { n: i + 1, title: if s.title == format!("Step {}", s.n) { format!("Step {}", i + 1) } else { s.title.clone() }, ..s })
        .collect();
    if steps.is_empty() {
        return Err("walk_me_through needs at least one step with what to do.".into());
    }
    let title = line(args.get("title"), 120);
    Ok(Walk { title: if title.is_empty() { "Steps for you to do".into() } else { title }, steps, ..Default::default() })
}

impl Walk {
    /// The card, as the chat page draws it.
    pub fn view(&self) -> Value {
        json!({ "title": self.title, "steps": self.steps.iter().map(|s| json!({ "n": s.n, "title": s.title, "do": s.todo, "url": s.url, "ask": s.ask, "secret": s.secret, "final": s.last, "run": s.run, "cwd": s.cwd })).collect::<Vec<_>>() })
    }
    fn step(&self, n: &Value) -> Option<&Step> {
        let n = js::string(Some(n)).parse::<usize>().ok()?;
        self.steps.iter().find(|s| s.n == n)
    }

    /// The card's answer (`note`, JSON from the page: done, stopped, why, values) in plain words for the model. A
    /// secret's value is never in it, whatever the page sent.
    pub fn result(&self, note: &str, who: &str) -> String {
        let Some(a) = serde_json::from_str::<Value>(note).ok().filter(Value::is_object) else {
            return format!("{who} didn't finish the steps. Say what is still left for them to do, and carry on with what you can.");
        };
        let all = self.steps.len();
        let done = (a["done"].as_f64().unwrap_or(0.0).max(0.0) as usize).min(all);
        let mut lines: Vec<String> = Vec::new();
        for s in &self.steps[..done] {
            if !s.secret.is_empty() {
                lines.push(format!("{}. {}: done; {}", s.n, s.title, if self.saved.contains(&s.secret) { format!("saved as {} in the locked store (you can't see it, and don't ask for it)", s.secret) } else { "no key was saved".into() }));
                continue;
            }
            let v = line(a["values"].get(s.n.to_string()), 300);
            let ran = match self.runs.get(&s.n) {
                Some(out) => format!("; the command ran: {}", js::slice(out, 1500)),
                None if !s.run.is_empty() => "; they did it themselves (the command was not run from the card)".into(),
                None => String::new(),
            };
            lines.push(format!("{}. {}: done{}{ran}", s.n, s.title, if v.is_empty() { String::new() } else { format!("; they entered: {v}") }));
        }
        let why = line(a.get("why"), 200);
        let head = if done >= all {
            format!("{who} did all {all} steps.")
        } else if js::truthy(a.get("stopped")) {
            format!("{who} stopped after {done} of {all} steps{}.", if why.is_empty() { String::new() } else { format!(": \"{why}\"") })
        } else {
            format!("{who} got through {done} of {all} steps.")
        };
        lines.insert(0, head);
        lines.push(if done >= all { "Now carry on with the part you can do yourself." } else { "Say what is still left, and carry on with what you can." }.into());
        lines.join("\n")
    }
}

/// hands-run.js splitLine: a command line as its program and arguments, quotes read.
fn split_line(line: &str) -> Vec<String> {
    let (mut out, mut cur, mut quote, mut any) = (Vec::new(), String::new(), None::<char>, false);
    for ch in line.trim().chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => (quote, any) = (Some(ch), true),
            None if ch.is_whitespace() => {
                if !cur.is_empty() || any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() || any {
        out.push(cur);
    }
    out
}

/// POST /api/walk-key { id, step, value }: a key pasted on the card goes straight into the locked store. The waiting
/// card is the permission, as for /api/approve, and only a step that asked for that key's name can save it.
pub fn post_walk_key(b: &Brain, c: &Call) -> Reply {
    let bd = crate::chat_memory::body(c);
    let id = js::string_or_empty(bd.get("id"));
    let value = js::string_or_empty(bd.get("value")).trim().to_string();
    let name = b.desk().walk(&id).and_then(|w| w.step(&bd["step"]).map(|s| s.secret.clone())).unwrap_or_default();
    if name.is_empty() || value.is_empty() || value.len() > MAX_KEY {
        return Reply::err(400, "This card isn't waiting for a key.");
    }
    match b.save_key(&name, &value) {
        Ok(()) => {
            b.desk().walk_did(&id, |w| {
                w.saved.insert(name.clone());
            });
            crate::logbook::log(&b.cfg(), "settings", &format!("walk-through card: saved {name} in the locked store"));
            Reply::ok(json!({ "ok": true, "name": name }))
        }
        Err(why) => Reply::ok(json!({ "ok": false, "why": why })),
    }
}

/// POST /api/walk-run { id, step }: Run pressed on a step with a command. The press is the OK; the command still goes
/// through every check of the Run Hand, and doesn't run while that Hand is off.
pub fn post_walk_run(b: &Brain, c: &Call) -> Reply {
    let bd = crate::chat_memory::body(c);
    let id = js::string_or_empty(bd.get("id"));
    let Some(step) = b.desk().walk(&id).and_then(|w| w.step(&bd["step"]).cloned()).filter(|s| !s.run.is_empty()) else { return Reply::err(400, "This card has no command to run.") };
    let cfg = b.cfg();
    if !crate::hands::hand_on(&cfg, "run", b.machine.os()) {
        return Reply::ok(json!({ "ok": false, "why": "The Run Hand is off (Settings, Hands, Run programs and scripts). Copy the command and run it yourself, or turn it on." }));
    }
    let mut parts = split_line(&step.run);
    if parts.is_empty() {
        return Reply::err(400, "This card has no command to run.");
    }
    let cmd = parts.remove(0);
    let cwd = if step.cwd.is_empty() { js::ps(&b.machine.home_dir) } else { step.cwd.clone() };
    crate::logbook::log(&cfg, "hands", &format!("walk-through card: step {} command started by your click", step.n));
    let env = crate::hands_routes::env_of(b, &cfg);
    let desk = b.desk();
    let never = std::sync::atomic::AtomicBool::new(false);
    match super::hands_run::run(&env, &json!({ "cmd": cmd, "args": parts, "cwd": cwd }), &|ev| desk.broadcast(ev), &never) {
        Ok(Ok(out)) => {
            desk.walk_did(&id, |w| {
                w.runs.insert(step.n, out.clone());
            });
            Reply::ok(json!({ "ok": true, "result": js::slice(out.lines().next().unwrap_or(""), 200) }))
        }
        Ok(Err(why)) => Reply::ok(json!({ "ok": false, "why": why })),
        Err(e) => Reply::ok(json!({ "ok": false, "why": e.to_string() })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk() -> Walk {
        clean(&json!({ "title": "Get a key", "steps": [
            { "title": "Sign in", "do": "Sign in on the site", "url": "https://example.com/login" },
            { "do": "Make a key and paste it", "secret": "hf_token" },
            { "do": "Say which plan you picked", "ask": "Plan name" },
            { "do": "Install it", "run": "npm install", "final": true }
        ] })).unwrap()
    }

    #[test]
    fn the_steps_are_made_safe_for_the_card() {
        let w = walk();
        assert_eq!((w.steps[1].title.as_str(), w.steps[1].secret.as_str(), w.steps[1].ask.as_str()), ("Step 2", "HF_TOKEN", "Paste HF_TOKEN here"));
        assert_eq!(w.view()["steps"][3]["final"], true);
        let odd = clean(&json!({ "steps": ["Do this", { "do": "" }, { "do": "x", "url": "javascript:alert(1)", "secret": "a b" }, { "do": "y", "url": "file:///etc/passwd" }, { "do": "z", "url": "ms-settings:windowsupdate" }] })).unwrap();
        assert_eq!(odd.steps.iter().map(|s| s.n).collect::<Vec<_>>(), [1, 2, 3, 4], "numbered as shown");
        assert_eq!(odd.steps.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(), ["", "", "", "ms-settings:windowsupdate"]);
        assert_eq!(odd.steps[1].secret, "");
        assert!(clean(&json!({ "title": "x", "steps": [] })).is_err());
        assert_eq!(clean(&json!({ "steps": vec!["a"; 40] })).unwrap().steps.len(), 12);
    }

    #[test]
    fn the_model_hears_what_was_done_and_never_the_key() {
        let mut w = walk();
        w.saved.insert("HF_TOKEN".into());
        w.runs.insert(4, "Finished with exit code 0 (success).".into());
        let t = w.result(r#"{"done":4,"values":{"2":"hf_abc123","3":"Free"},"saved":["OTHER"]}"#, "Sam");
        assert!(t.starts_with("Sam did all 4 steps."), "{t}");
        assert!(t.contains("saved as HF_TOKEN in the locked store") && t.contains("they entered: Free") && t.contains("the command ran: Finished"), "{t}");
        assert!(!t.contains("hf_abc123"), "{t}");
        let t = walk().result(r#"{"done":1,"stopped":true,"why":"No account"}"#, "Sam");
        assert!(t.starts_with("Sam stopped after 1 of 4 steps: \"No account\".") && t.ends_with("carry on with what you can."), "{t}");
        assert!(walk().result("", "Sam").starts_with("Sam didn't finish the steps."));
    }

    #[test]
    fn a_command_line_is_split_with_its_quotes_read() {
        assert_eq!(split_line(r#"powershell -NoProfile -Command "Get-Date; 'a b'" """#), ["powershell", "-NoProfile", "-Command", "Get-Date; 'a b'", ""]);
    }
}
