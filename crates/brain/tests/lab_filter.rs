// The lesson filter, hand review and guards (lab_filter.rs) on a made-up home: scoring with pass and fail counts,
// marks written for Clean, the never-train mark, held-out jobs, and training plans refusing a guarded set.

use lightsmith_brain::lab::lab_dir;
use lightsmith_brain::{find, lab_filter, Brain, Call, Home, Machine, Reply, ROUTES};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Home_ {
    root: PathBuf,
    brain: Brain,
}

impl Drop for Home_ {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn home(tag: &str) -> Home_ {
    let root = std::env::temp_dir().join(format!("ls-filter-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home").join("inn").join("bob")).unwrap();
    std::fs::write(root.join("config.json"), "{}").unwrap();
    std::fs::write(root.join("home").join("inn").join("bob").join("settings.json"), "{}").unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    Home_ { root, brain: Brain::with_machine(h, Machine::test()) }
}

fn call(b: &Brain, path: &str, body: Value) -> Reply {
    let mut c = Call::get(path);
    c.method = "POST".into();
    c.body = Some(body);
    c.local = true;
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let r = find(&groups, "POST", path).expect("a route");
    (r.handle)(b, &c)
}

fn lesson(idea: &str, ask: &str, tool: Option<&str>) -> Value {
    let mut msgs = vec![json!({ "role": "user", "content": ask })];
    if let Some(t) = tool {
        msgs.push(json!({ "role": "assistant", "set": "main", "content": "", "tool_calls": [{ "function": { "name": t, "arguments": "{}" } }] }));
        msgs.push(json!({ "role": "tool", "content": "result" }));
    }
    msgs.push(json!({ "role": "assistant", "content": "<think>ok</think>Done." }));
    json!({ "idea": idea, "job": "tools", "messages": msgs })
}

/// A set "web" with three lessons: a clean tool call, a made-up tool, and one with no tool call.
fn make_set(b: &Brain) -> PathBuf {
    let dir = lab_dir(&b.cfg()).join("lessons").join("web");
    std::fs::create_dir_all(&dir).unwrap();
    let ls = [lesson("a", "Search the weather in Paris", Some("web_search")), lesson("b", "Read my notes file", Some("read_file")), lesson("c", "Say hello", None)];
    std::fs::write(dir.join("lessons.jsonl"), ls.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
    std::fs::write(dir.join("toolsets.json"), json!({ "main": { "tools": [{ "function": { "name": "web_search" } }] } }).to_string()).unwrap();
    std::fs::write(dir.join("write.json"), json!({ "name": "Web lessons" }).to_string()).unwrap();
    dir
}

#[test]
fn scores_marks_and_guards_a_set() {
    let h = home("all");
    let b = &h.brain;
    let dir = make_set(b);
    let cfg = b.cfg();

    // The list: the set, the three checks, no held-out jobs yet.
    let r = call(b, "/api/lab/filter", json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["sets"][0]["id"], "web");
    assert_eq!(r.body["sets"][0]["neverTrain"], false);
    assert_eq!(r.body["checks"].as_array().unwrap().len(), 3);
    assert_eq!(r.body["heldOutJobs"], 0);

    // Scored: "b" fails Clean tool calls; the other two wait on the rules still to come.
    let r = call(b, "/api/lab/filter", json!({ "id": "web" }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["counts"]["total"], 3);
    assert_eq!(r.body["counts"]["failed"], 1);
    assert_eq!(r.body["counts"]["unscored"], 2);
    assert_eq!(r.body["counts"]["passed"], 0);
    let bad = r.body["lessons"].as_array().unwrap().iter().find(|l| l["key"] == "b").unwrap().clone();
    assert!(bad["reasons"][0].as_str().unwrap().contains("read_file"), "{bad}");
    assert_eq!(r.body["lessons"][0]["answer"], "Done.");
    // The counts are left in the set's folder for the run ledger, and don't move the set's content id.
    let summary: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("filter.json")).unwrap()).unwrap();
    assert_eq!((summary["passed"].as_u64(), summary["failed"].as_u64(), summary["unscored"].as_u64()), (Some(0), Some(1), Some(2)));

    // Hand review: "a" right passes it; "c" wrong fails it and is written in Clean's form.
    assert_eq!(call(b, "/api/lab/filter/mark", json!({ "id": "web", "key": "a", "mark": "right" })).status, 200);
    let r = call(b, "/api/lab/filter/mark", json!({ "id": "web", "key": "c", "mark": "wrong", "why": "says nothing" }));
    assert_eq!(r.body["wrong"], 1, "{}", r.body);
    let r = call(b, "/api/lab/filter", json!({ "id": "web", "show": "passed" }));
    assert_eq!((r.body["counts"]["passed"].as_u64(), r.body["counts"]["failed"].as_u64()), (Some(1), Some(2)));
    assert_eq!(r.body["found"], 1);
    assert_eq!(r.body["lessons"][0]["key"], "a");
    let clean = lab_filter::clean_review_file(&cfg, "web").expect("Clean's review file");
    let cr: Value = serde_json::from_str(&std::fs::read_to_string(&clean).unwrap()).unwrap();
    assert_eq!(cr, json!({ "wrong": [{ "folder": "web", "idea": "c", "why": "says nothing" }] }));
    assert_eq!(lab_filter::passed_lessons(&cfg, "web").unwrap().len(), 1);
    // Clearing the last wrong mark removes Clean's file.
    call(b, "/api/lab/filter/mark", json!({ "id": "web", "key": "c", "mark": "clear" }));
    assert!(lab_filter::clean_review_file(&cfg, "web").is_none());
    assert_eq!(call(b, "/api/lab/filter/mark", json!({ "id": "web", "key": "a", "mark": "maybe" })).status, 400);

    // Nothing stops teaching it yet.
    let file = dir.join("lessons.jsonl");
    assert!(lab_filter::train_problems(&cfg, "Web lessons", &file).is_empty());

    // Never train: the mark is a file in the set's folder, and training refuses the set.
    let r = call(b, "/api/lab/filter/never-train", json!({ "id": "web", "on": true, "why": "poisoned in November" }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(std::fs::read_to_string(dir.join("NEVER-TRAIN")).unwrap().trim(), "poisoned in November");
    let p = lab_filter::train_problems(&cfg, "Web lessons", &file);
    assert_eq!(p.len(), 1);
    assert!(p[0].contains("never train") && p[0].contains("poisoned"), "{p:?}");
    assert_eq!(call(b, "/api/lab/filter", json!({})).body["sets"][0]["neverTrain"], true);
    call(b, "/api/lab/filter/never-train", json!({ "id": "web", "on": false }));
    assert!(!dir.join("NEVER-TRAIN").exists());

    // Held-out jobs: a lesson whose first ask matches one fails, and training refuses the set.
    let g = lab_dir(&cfg).join("guards");
    std::fs::create_dir_all(&g).unwrap();
    std::fs::write(g.join("held-out.jsonl"), json!({ "prompt": "say HELLO!" }).to_string() + "\n" + &json!({ "messages": [{ "role": "user", "content": "Not in the set" }] }).to_string() + "\n").unwrap();
    let r = call(b, "/api/lab/filter", json!({ "id": "web" }));
    assert_eq!(r.body["heldOutJobs"], 2);
    assert_eq!(r.body["counts"]["heldOut"], 1);
    let p = lab_filter::train_problems(&cfg, "Web lessons", &file);
    assert!(p.len() == 1 && p[0].contains("1 lesson that matches a held-out test job"), "{p:?}");
}

#[test]
fn the_filter_is_for_this_computer_only() {
    let h = home("remote");
    make_set(&h.brain);
    let mut c = Call::get("/api/lab/filter");
    c.method = "POST".into();
    c.body = Some(json!({ "id": "web" }));
    c.local = false;
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let r = (find(&groups, "POST", "/api/lab/filter").unwrap().handle)(&h.brain, &c);
    assert_ne!(r.status, 200);
    assert!(Path::new(&h.root).exists());
}
