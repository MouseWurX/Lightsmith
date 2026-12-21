// Cloud helpers (cloud.js, tools.js ask_cloud): paid AI services the assistant may hand one whole job to. Off unless
// switched on in Settings, Cloud helpers, with a model picked and the service's key on this computer.
//
// - Which helpers are on: brains.rs cloud_helpers (the built-in list, then the older config.json "cloud" entries).
// - Every use shows a card, even with Skip approvals on (Bob's alwaysAsk): it costs money and the text leaves the
//   computer. The tool's answer ends the turn (endsTurn).
// - The key is looked up by name through the app's key source (web.rs brain_keys) and goes to curl on its standard
//   input (Fetch::send_web), never on a command line or into a message; an error that echoes it has it taken out.
// - One request, not streamed, to the helper's fixed address: Anthropic's Messages API or OpenAI-style chat
//   completions. A connect limit only, as for every model server.

use crate::brains::Helper;
use crate::js;
use crate::outside::{Cut, Fetch};
use serde_json::{json, Value};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The helpers switched on, with a key found here (brains.rs cloud_helpers). None without the computer's details.
pub fn helpers(env: &super::Env) -> Vec<Helper> {
    match env.machine.as_ref() {
        Some(m) => crate::brains::cloud_helpers(&env.cfg, &|k| crate::brains::key_found(&env.cfg, m, k)),
        None => Vec::new(),
    }
}

/// The prompt's line naming the helpers (brain-prompting.js withLimits), front desk only. Bob's "cloud copies of
/// you" with their pun names reads as plain helpers here.
pub fn prompt_line(who: &str, helpers: &[Helper]) -> String {
    if helpers.is_empty() {
        return String::new();
    }
    let list = helpers.iter().map(|h| format!("{} runs on {} {}", h.id, h.name, h.model)).collect::<Vec<_>>().join("; ");
    format!("\n\nCloud helpers {who} switched on (use ask_cloud only for jobs too big for you, or when asked; each use is approved and costs money): {list}.")
}

fn find<'a>(helpers: &'a [Helper], provider: &str) -> Option<&'a Helper> {
    helpers.iter().find(|h| h.id == provider || h.name == provider)
}

fn arg(args: &Value, k: &str) -> String {
    match args.get(k) {
        None | Some(Value::Null) => if k == "task" { "undefined".into() } else { String::new() },
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// tools.js ask_cloud check: the card's words, or why the call can't go (thrown in Node).
pub fn check(helpers: &[Helper], args: &Value) -> Result<String, String> {
    let Some(c) = find(helpers, &arg(args, "provider")) else { return Err("That cloud helper isn't switched on.".into()) };
    let task = arg(args, "task");
    let more = if js::len16(&task) > 300 { "\u{2026}" } else { "" };
    Ok(format!("Send this job to the cloud helper on {} ({}). It costs money (usually cents for a job like this), and this text leaves your computer: \"{}{more}\"", c.name, c.model, js::slice(&task, 300)))
}

/// What came back: the answer and the tokens the service counted, when it said.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub text: String,
    pub used_in: Option<Value>,
    pub used_out: Option<Value>,
}

/// cloud.js askCloud: one request, read whole. `key` is the value the app's key source gives for the helper's key
/// name (empty when none).
pub fn ask(fetch: &dyn Fetch, c: &Helper, task: &str, key: &str, stop: &AtomicBool) -> Result<Answer, String> {
    let key = key.trim();
    if key.is_empty() {
        return Err(format!("No key for {} on this computer.", c.name));
    }
    if !c.base.starts_with("https://") {
        return Err(format!("{} has an address that isn't https, so nothing was sent.", c.name));
    }
    let body = json!({ "model": c.model, "max_tokens": c.max_tokens, "messages": [{ "role": "user", "content": task }] });
    let (url, headers) = if c.anthropic {
        (format!("{}/messages", c.base), vec![("content-type".to_string(), "application/json".to_string()), ("x-api-key".to_string(), key.to_string()), ("anthropic-version".to_string(), "2023-06-01".to_string())])
    } else {
        (format!("{}/chat/completions", c.base.trim_end_matches('/')), vec![("content-type".to_string(), "application/json".to_string()), ("authorization".to_string(), format!("Bearer {key}"))])
    };
    let cut = Cut::new();
    let done = AtomicBool::new(false);
    let scrub = |t: &str| if key.len() >= 8 { t.replace(key, "[key]") } else { t.to_string() };
    // Stop cuts the request under way: a watcher looks every tenth of a second until the answer is read.
    let read = std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::SeqCst) {
                if stop.load(Ordering::SeqCst) {
                    cut.cut();
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let r = (|| {
            let mut opened = fetch.send_web("POST", &url, &headers, body.to_string().as_bytes(), &cut).map_err(|e| if stop.load(Ordering::SeqCst) { "Stopped.".to_string() } else { format!("can't reach {} ({e})", c.name) })?;
            let mut text = String::new();
            opened.body.read_to_string(&mut text).map_err(|e| format!("{} stopped answering ({e})", c.name))?;
            Ok::<_, String>((opened.status, text))
        })();
        done.store(true, Ordering::SeqCst);
        r
    });
    let (status, text) = read.map_err(|e| scrub(&e))?;
    if !(200..300).contains(&status) {
        return Err(format!("{} returned {status}: {}", c.name, js::slice(&scrub(&text), 200)));
    }
    let j: Value = serde_json::from_str(&text).map_err(|_| format!("{} sent an answer that isn't JSON.", c.name))?;
    let present = |v: Option<&Value>| v.filter(|v| !v.is_null()).cloned();
    if c.anthropic {
        let words = j["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "text").map(|b| b["text"].as_str().map(str::to_string).unwrap_or_else(|| b["text"].to_string())).collect::<Vec<_>>().join("\n");
        return Ok(Answer { text: if words.is_empty() { "(no answer)".into() } else { words }, used_in: present(j.pointer("/usage/input_tokens")), used_out: present(j.pointer("/usage/output_tokens")) });
    }
    let words = j.pointer("/choices/0/message/content").filter(|v| js::truthy(Some(v))).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
    Ok(Answer { text: words.unwrap_or_else(|| "(no answer)".into()), used_in: present(j.pointer("/usage/prompt_tokens")), used_out: present(j.pointer("/usage/completion_tokens")) })
}

/// The answer as it goes into the chat, under a line naming the helper and the tokens used.
pub fn shown(c: &Helper, a: &Answer) -> String {
    let num = |v: &Option<Value>| v.as_ref().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).unwrap_or_else(|| "undefined".into());
    let used = if a.used_in.is_some() { format!(" ({} tokens in, {} out)", num(&a.used_in), num(&a.used_out)) } else { String::new() };
    format!("\n\n**From the cloud helper ({}{used}):**\n\n{}", c.name, a.text)
}

/// The helper a call names, for the run after its card (None: it was switched off in between).
pub fn pick(helpers: &[Helper], args: &Value) -> Option<Helper> {
    find(helpers, &arg(args, "provider")).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::Opened;
    use std::sync::{Arc, Mutex};

    struct Fake {
        status: u16,
        body: String,
        sent: Mutex<Vec<(String, Vec<(String, String)>, String)>>,
    }

    impl Fetch for Fake {
        fn open(&self, _m: &str, _u: &str, _h: &[(String, String)], _c: &Arc<Cut>) -> Result<Opened, String> {
            Err("not this way".into())
        }
        fn send_web(&self, _m: &str, url: &str, headers: &[(String, String)], body: &[u8], _c: &Arc<Cut>) -> Result<Opened, String> {
            self.sent.lock().unwrap().push((url.to_string(), headers.to_vec(), String::from_utf8_lossy(body).to_string()));
            Ok(Opened { status: self.status, headers: Vec::new(), body: Box::new(std::io::Cursor::new(self.body.clone().into_bytes())) })
        }
    }

    fn fake(status: u16, body: &str) -> Fake {
        Fake { status, body: body.into(), sent: Mutex::new(Vec::new()) }
    }

    fn helper(anthropic: bool) -> Helper {
        Helper { id: "h".into(), name: "Svc".into(), base: "https://api.example.com/v1".into(), anthropic, key: "SVC_KEY".into(), model: "m-1".into(), max_tokens: json!(4000) }
    }

    #[test]
    fn helpers_need_the_switch_a_model_and_a_key() {
        let cfg = json!({ "cloudHelpers": { "anthropic": { "enabled": true }, "openai": { "enabled": true }, "gemini": { "enabled": true, "model": "g-1", "maxTokens": 900 } } });
        let has = |k: &str| k == "ANTHROPIC_API_KEY" || k == "GEMINI_API_KEY" || k == "OPENAI_API_KEY";
        let h = crate::brains::cloud_helpers(&cfg, &has);
        // OpenAI has no default model, so it waits for one to be picked.
        assert_eq!(h.iter().map(|h| (h.id.as_str(), h.model.as_str())).collect::<Vec<_>>(), vec![("anthropic", "claude-sonnet-5-5"), ("gemini", "g-1")]);
        assert!(h[0].anthropic && !h[1].anthropic);
        assert_eq!((h[0].max_tokens.clone(), h[1].max_tokens.clone()), (json!(4000), json!(900)));
        assert!(crate::brains::cloud_helpers(&cfg, &|_| false).is_empty(), "no key, no helper");
        // The older list: switched on with a key name that has a key; a name already listed is left out.
        let old = json!({ "cloud": [{ "name": "Mine", "enabled": true, "apiKeyEnv": "MINE_KEY", "baseUrl": "https://x.example/v1", "model": "x-1" }, { "name": "Off", "enabled": false, "apiKeyEnv": "MINE_KEY" }] });
        let h = crate::brains::cloud_helpers(&old, &|k| k == "MINE_KEY");
        assert_eq!(h, vec![Helper { id: "Mine".into(), name: "Mine".into(), base: "https://x.example/v1".into(), anthropic: false, key: "MINE_KEY".into(), model: "x-1".into(), max_tokens: json!(4000) }]);
    }

    #[test]
    fn the_prompt_line_and_card_name_the_service_plainly() {
        let h = vec![helper(true)];
        assert_eq!(prompt_line("Sam", &h), "\n\nCloud helpers Sam switched on (use ask_cloud only for jobs too big for you, or when asked; each use is approved and costs money): h runs on Svc m-1.");
        assert_eq!(prompt_line("Sam", &[]), "");
        assert_eq!(check(&h, &json!({ "provider": "Svc", "task": "Sum it" })).unwrap(), "Send this job to the cloud helper on Svc (m-1). It costs money (usually cents for a job like this), and this text leaves your computer: \"Sum it\"");
        let long = "x".repeat(301);
        assert!(check(&h, &json!({ "provider": "h", "task": long })).unwrap().ends_with("x\u{2026}\""));
        assert_eq!(check(&h, &json!({ "provider": "nope", "task": "t" })).unwrap_err(), "That cloud helper isn't switched on.");
    }

    #[test]
    fn anthropic_gets_one_messages_request_and_its_text_back() {
        let f = fake(200, r#"{"content":[{"type":"text","text":"Four."},{"type":"tool_use"},{"type":"text","text":"Done."}],"usage":{"input_tokens":12,"output_tokens":3}}"#);
        let a = ask(&f, &helper(true), "2+2?", "sk-secret-123456", &AtomicBool::new(false)).unwrap();
        assert_eq!(a, Answer { text: "Four.\nDone.".into(), used_in: Some(json!(12)), used_out: Some(json!(3)) });
        let sent = f.sent.lock().unwrap();
        assert_eq!(sent[0].0, "https://api.example.com/v1/messages");
        assert!(sent[0].1.contains(&("x-api-key".into(), "sk-secret-123456".into())) && sent[0].1.contains(&("anthropic-version".into(), "2023-06-01".into())));
        assert_eq!(serde_json::from_str::<Value>(&sent[0].2).unwrap(), json!({ "model": "m-1", "max_tokens": 4000, "messages": [{ "role": "user", "content": "2+2?" }] }));
        assert_eq!(shown(&helper(true), &a), "\n\n**From the cloud helper (Svc (12 tokens in, 3 out)):**\n\nFour.\nDone.");
    }

    #[test]
    fn openai_style_services_use_chat_completions() {
        let f = fake(200, r#"{"choices":[{"message":{"content":"Hi."}}]}"#);
        let a = ask(&f, &helper(false), "Say hi", "sk-secret-123456", &AtomicBool::new(false)).unwrap();
        assert_eq!(a, Answer { text: "Hi.".into(), used_in: None, used_out: None });
        assert_eq!(shown(&helper(false), &a), "\n\n**From the cloud helper (Svc):**\n\nHi.");
        let sent = f.sent.lock().unwrap();
        assert_eq!(sent[0].0, "https://api.example.com/v1/chat/completions");
        assert!(sent[0].1.contains(&("authorization".into(), "Bearer sk-secret-123456".into())));
        let empty = fake(200, r#"{"choices":[]}"#);
        assert_eq!(ask(&empty, &helper(false), "t", "sk-secret-123456", &AtomicBool::new(false)).unwrap().text, "(no answer)");
    }

    #[test]
    fn failures_say_why_and_never_show_the_key() {
        let f = fake(401, "bad key sk-secret-123456 given");
        assert_eq!(ask(&f, &helper(false), "t", "sk-secret-123456", &AtomicBool::new(false)).unwrap_err(), "Svc returned 401: bad key [key] given");
        assert_eq!(ask(&f, &helper(false), "t", "  ", &AtomicBool::new(false)).unwrap_err(), "No key for Svc on this computer.");
        let mut plain = helper(false);
        plain.base = "http://api.example.com/v1".into();
        assert_eq!(ask(&f, &plain, "t", "sk-secret-123456", &AtomicBool::new(false)).unwrap_err(), "Svc has an address that isn't https, so nothing was sent.");
        assert_eq!(f.sent.lock().unwrap().len(), 1, "only the first call reached the service");
    }
}
