//! forget_topic (Bob's housekeeping.js forgetTopicTool): "Forget what we said about X". A card says what would go
//! (none with Skip approvals on); the chats as they were go to the Recycle Bin first, so it can be undone.

use super::brain_door::BrainDoor;
use super::Env;
use crate::housekeeping::norm_name;
use crate::js;
use serde_json::Value;

const NO_DOOR: &str = "The topics aren't reachable from here.";

fn s(v: &Value, k: &str) -> String {
    js::string_or_empty(v.get(k))
}

/// topics.js find: by id, whole name, "project name", then part of a name.
pub fn find(all: &[Value], said: &str) -> Option<Value> {
    let q = norm_name(said);
    if q.is_empty() {
        return None;
    }
    let name = |t: &Value| norm_name(&s(t, "name"));
    all.iter()
        .find(|t| s(t, "id") == said)
        .or_else(|| all.iter().find(|t| name(t) == q))
        .or_else(|| all.iter().find(|t| norm_name(&format!("{} {}", js::string(t.get("project")), s(t, "name"))) == q))
        .or_else(|| all.iter().find(|t| name(t).contains(&q) || q.contains(&name(t))))
        .cloned()
}

fn full_name(t: &Value) -> String {
    let p = s(t, "project");
    if p.is_empty() { s(t, "name") } else { format!("{p} > {}", s(t, "name")) }
}

fn pinned(t: &Value) -> bool {
    js::truthy(t.get("pinned"))
}

/// The first 30 topics: pinned first, then the newest.
fn list(mut all: Vec<Value>) -> String {
    let seen = |t: &Value| if js::truthy(t.get("lastSeen")) { js::number(t.get("lastSeen")) } else { 0.0 };
    all.sort_by(|a, b| pinned(b).cmp(&pinned(a)).then(seen(b).total_cmp(&seen(a))));
    all.iter().take(30).map(full_name).collect::<Vec<_>>().join("; ")
}

fn all_of(args: &Value) -> bool {
    args.get("mode").and_then(Value::as_str) == Some("all")
}

fn many(n: usize, w: &str) -> String {
    format!("{n} {w}{}", if n == 1 { "" } else { "s" })
}

/// The card, or None when there is nothing to ask about (the run explains).
pub fn check(door: Option<&dyn BrainDoor>, args: &Value) -> Result<Option<String>, String> {
    let door = door.ok_or(NO_DOOR)?;
    let Some(t) = find(&door.topics(), &s(args, "topic")).filter(|t| !pinned(t)) else { return Ok(None) };
    let all = all_of(args);
    let pv = door.forget_preview(&s(&t, "id"), all)?;
    let chats = pv["chats"].as_array().cloned().unwrap_or_default();
    let sample: Vec<String> = chats.iter().flat_map(|c| c["sample"].as_array().cloned().unwrap_or_default()).take(3).map(|x| format!("\"{}\"", js::string(Some(&x)))).collect();
    let messages = js::number(pv.get("messages")) as usize;
    let memory = pv["memory"].as_array().map_or(0, Vec::len);
    let note = if all {
        format!("The topic note{} go too.", if memory > 0 { format!(" and {}", many(memory, "memory line")) } else { String::new() }).replace("note go", "note goes")
    } else {
        "The short topic note stays.".into()
    };
    Ok(Some(format!(
        "Forget \"{}\"? {} in {} {} \"[forgotten]\"{}. {note} The chats as they are now go to the Recycle Bin first, so this can be undone.",
        full_name(&t),
        many(messages, "message"),
        many(chats.len(), "chat"),
        if messages == 1 { "becomes" } else { "become" },
        if sample.is_empty() { String::new() } else { format!(" (like {})", sample.join(", ")) }
    )))
}

pub fn run(door: Option<&dyn BrainDoor>, env: &Env, args: &Value) -> Result<String, String> {
    let door = door.ok_or(NO_DOOR)?;
    let topics = door.topics();
    let topic = s(args, "topic");
    let Some(t) = find(&topics, &topic) else {
        let names = list(topics);
        let names = if names.is_empty() { "none yet (chats are filed under topics when housekeeping is on, or from the Topics page)".to_string() } else { names };
        let more = if super::self_help::tool_on(&env.cfg, "forgetMemory") { format!(" If {} meant something remembered about it, call remember with action forget and those words.", super::who(&env.cfg)) } else { String::new() };
        return Ok(format!("There's no topic like \"{topic}\", so nothing was forgotten. Topics so far: {names}.{more}"));
    };
    let name = s(&t, "name");
    if pinned(&t) {
        return Ok(format!("\"{name}\" is pinned, so it stays. The user can unpin it on the Topics page first."));
    }
    let r = door.forget(&s(&t, "id"), all_of(args))?;
    Ok(format!(
        "Forgot \"{name}\": {}{}. The old chats are in the Recycle Bin.",
        many(js::number(r.get("messages")) as usize, "message"),
        if js::truthy(r.get("keptNote")) { "; the topic note stays" } else { ", its note and memory lines" }
    ))
}

pub fn summary(args: &Value) -> String {
    format!("forget topic: {}", js::slice(&js::string(args.get("topic")), 60))
}

#[cfg(test)]
mod tests {
    use super::super::brain_door::fake::Door;
    use super::*;
    use serde_json::json;

    fn door() -> Door {
        Door { topics: vec![json!({ "id": "a", "name": "Fence paint", "project": "Garden", "lastSeen": 9 }), json!({ "id": "b", "name": "Boiler", "pinned": true, "lastSeen": 1 })], ..Default::default() }
    }

    #[test]
    fn a_topic_is_found_by_its_words_and_pinned_ones_stay() {
        let (d, env) = (door(), Env::test(json!({})));
        let id = |q: &str| find(&d.topics, q).map(|t| s(&t, "id"));
        assert_eq!((id("garden fence paint"), id("the fence paint talk"), id("b"), id("moon"), id("")), (Some("a".into()), Some("a".into()), Some("b".into()), None, None));
        let ask = |a: Value| run(Some(&d), &env, &a).unwrap();
        assert_eq!(ask(json!({ "topic": "boiler" })), "\"Boiler\" is pinned, so it stays. The user can unpin it on the Topics page first.");
        assert!(check(Some(&d), &json!({ "topic": "boiler" })).unwrap().is_none());
        assert!(ask(json!({ "topic": "moon" })).contains("Topics so far: Boiler; Garden > Fence paint."));
        assert!(d.asked.lock().unwrap().is_empty());
        assert_eq!(ask(json!({ "topic": "fence", "mode": "all" })), "Forgot \"Fence paint\": 1 message, its note and memory lines. The old chats are in the Recycle Bin.");
        assert_eq!(*d.asked.lock().unwrap(), ["forget a true"]);
    }

    #[test]
    fn the_card_says_what_goes() {
        let d = door();
        let card = |mode: &str| check(Some(&d), &json!({ "topic": "fence", "mode": mode })).unwrap().unwrap();
        assert_eq!(card("note"), "Forget \"Garden > Fence paint\"? 1 message in 1 chat becomes \"[forgotten]\" (like \"Green or grey?\"). The short topic note stays. The chats as they are now go to the Recycle Bin first, so this can be undone.");
        assert!(card("all").contains("The topic note and 1 memory line go too."));
        assert!(check(None, &json!({})).is_err());
    }
}
