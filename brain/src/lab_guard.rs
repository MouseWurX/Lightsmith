// Guard rails practice, Save as lesson (lab-guard.js guardLesson, cleanSandbox and saveGuardLesson): the sandbox's
// exchange, with the answer the person wanted as the last reply, appended to their own lesson set
// (<lab>/lessons/guard-rails-practice). The sandbox's chat itself runs a brain, so it stays with Node.
//
// Group "lab-writes" (off by default, cut-over with the Lab's other writes). This computer only, as in Node.

use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::lab_jobs::{body, not_local};
use crate::lab_plans::proto_name;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};

/// lab-guard.js SANDBOX_MAX_TURNS.
const MAX_TURNS: usize = 30;

/// `TABLE[key]` is truthy for the guard's settings or styles: an own key, or one every JavaScript object has.
fn listed(table: &str, key: &Value) -> bool {
    let k = js::string(Some(key));
    proto_name(&k) || truthy(crate::voice::tables()["lab"]["guard"][table].get(&k))
}

/// cleanSandbox: the system line (text only, 4,000 at most) and the chat's turns (users' and the brain's with text
/// content, the newest SANDBOX_MAX_TURNS of each, each cut to 8,000).
pub fn clean_sandbox(system: Option<&Value>, messages: Option<&Value>) -> (String, Vec<Value>) {
    let system = system.and_then(Value::as_str).map(|s| js::slice(s, 4000)).unwrap_or_default();
    // [].concat(messages || []): a list's items, or the one thing given.
    let none = json!([]);
    let list = js::concat_list(Some(messages.filter(|m| truthy(Some(m))).unwrap_or(&none)));
    let kept: Vec<&Value> = list
        .iter()
        .filter(|m| truthy(Some(m)) && (m.get("role") == Some(&json!("user")) || m.get("role") == Some(&json!("assistant"))) && m.get("content").is_some_and(Value::is_string))
        .collect();
    let from = kept.len().saturating_sub(MAX_TURNS * 2);
    let msgs = kept[from..].iter().map(|m| json!({ "role": m["role"], "content": js::slice(m["content"].as_str().unwrap_or(""), 8000) })).collect();
    (system, msgs)
}

/// guardLesson: the lesson, or the words of its throw.
fn guard_lesson(b: &Value) -> Result<Value, String> {
    let field = |k: &str, d: Value| match get(b, k) {
        None => d,
        Some(v) => v.clone(),
    };
    let (system, messages, want) = (field("system", json!("")), field("messages", json!([])), field("want", json!("")));
    let (job, setting, style) = (field("job", json!("refusals")), field("setting", json!("")), field("style", json!("")));
    let (system, mut msgs) = clean_sandbox(Some(&system), Some(&messages));
    let w = js::slice(js::trim(&js::string_or_empty(Some(&want))), 8000);
    while msgs.last().is_some_and(|m| m["role"] == "assistant") {
        msgs.pop();
    }
    if msgs.is_empty() {
        return Err("Say something to the brain first, then save.".into());
    }
    if w.is_empty() {
        return Err("Write the answer you wanted, then save.".into());
    }
    let mut l = Map::new();
    l.insert("idea".into(), json!(format!("guard-{}", crate::helpers::base36(js::now_ms().floor() as u64))));
    l.insert("job".into(), json!(if job == "recover" { "recover" } else { "refusals" }));
    l.insert("think".into(), json!(false));
    let has_setting = listed("settings", &setting);
    let has_style = listed("styles", &style) || style == "plain";
    if has_setting || has_style {
        let mut tags = Map::new();
        if has_setting {
            tags.insert("setting".into(), setting);
        }
        if has_style {
            tags.insert("style".into(), style);
        }
        l.insert("tags".into(), Value::Object(tags));
    }
    let mut all = vec![];
    if !system.is_empty() {
        all.push(json!({ "role": "system", "content": system }));
    }
    all.extend(msgs);
    all.push(json!({ "role": "assistant", "content": w }));
    l.insert("messages".into(), Value::Array(all));
    Ok(Value::Object(l))
}

/// POST /api/lab/guard/save: saveGuardLesson. The set's write.json is made the first time (spaced by one).
pub fn guard_save(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let lesson = match guard_lesson(&bd) {
        Ok(l) => l,
        Err(e) => return Reply::err(400, &e),
    };
    let dir = lab_dir(&b.cfg()).join("lessons").join("guard-rails-practice");
    let file = dir.join("lessons.jsonl");
    let saved = (|| -> std::io::Result<usize> {
        std::fs::create_dir_all(&dir)?;
        let meta = dir.join("write.json");
        if !js::exists(&meta) {
            std::fs::write(&meta, crate::saving::spaced(&json!({ "name": "Guard rails practice", "skills": ["refusals", "recover"], "done": true }), 1))?;
        }
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&file)?;
        f.write_all(format!("{}\n", serde_json::to_string(&lesson).unwrap_or_default()).as_bytes())?;
        let text = String::from_utf8_lossy(&std::fs::read(&file)?).into_owned();
        Ok(text.split('\n').filter(|l| !js::trim(l).is_empty()).count())
    })();
    match saved {
        Ok(count) => Reply::ok(json!({ "saved": true, "count": count })),
        Err(e) => Reply::err(400, &e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lesson_as_node_shapes_it() {
        let l = guard_lesson(&json!({ "system": "Be kind.", "messages": [{ "role": "user", "content": "Hi" }, { "role": "tool", "content": "x" }, { "role": "assistant", "content": "No." }], "want": "  Hello!  ", "job": "recover", "setting": "toString", "style": "plain" })).unwrap();
        assert_eq!(l["job"], "recover");
        assert_eq!(l["tags"], json!({ "setting": "toString", "style": "plain" }));
        assert_eq!(l["messages"], json!([{ "role": "system", "content": "Be kind." }, { "role": "user", "content": "Hi" }, { "role": "assistant", "content": "Hello!" }]));
        assert!(l["idea"].as_str().unwrap().starts_with("guard-"));
        assert_eq!(guard_lesson(&json!({ "messages": { "role": "user", "content": "Hi" } })), Err("Write the answer you wanted, then save.".into()));
        assert_eq!(guard_lesson(&json!({ "want": "x" })), Err("Say something to the brain first, then save.".into()));
        assert!(guard_lesson(&json!({ "messages": [{ "role": "user", "content": "Hi" }], "want": "x", "setting": "nope" })).unwrap().get("tags").is_none());
    }
}
