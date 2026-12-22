// Routines (routines.rs): what parity can't compare, because Bob gives new routines a random id (New routine, bringing
// a saved routine in), and the parts that are not ported and answer 501 (running one, bringing in an n8n workflow).
// The rest of GET and POST /api/routines is compared with Node on the routines home (tests/parity.rs).

use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply};
use serde_json::{json, Value};
use std::path::PathBuf;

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
    let root = std::env::temp_dir().join(format!("ls-routines-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
    std::fs::write(root.join("config.json"), serde_json::to_string(&json!({ "routinesOut": root.join("out") })).unwrap()).unwrap();
    std::fs::write(root.join("home/inn/bob/settings.json"), r#"{ "hands": { "enabled": true, "routines": { "on": true } } }"#).unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    Home_ { brain: Brain::with_machine(h, Machine::test()), root }
}

fn post(b: &Brain, body: Value) -> Reply {
    let r = find(&["routines".to_string()], "POST", "/api/routines").expect("POST /api/routines");
    (r.handle)(b, &Call::post("/api/routines", body))
}

fn get(b: &Brain, path: &str) -> Reply {
    let r = find(&["routines".to_string()], "GET", "/api/routines").expect("GET /api/routines");
    (r.handle)(b, &Call::get(path))
}

fn read(p: PathBuf) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap().replace("\r\n", "\n")).unwrap()
}

/// New routine: an id of r and ten hex digits, a Run now start, its first version kept, off and waiting for an OK.
#[test]
fn a_new_routine_gets_its_own_id_and_needs_an_ok() {
    let h = home("new");
    let r = post(&h.brain, json!({ "create": "  Morning round  " }));
    assert_eq!(r.status, 200, "{}", r.body);
    let v = &r.body["routine"];
    let id = v["id"].as_str().unwrap().to_string();
    assert!(id.len() == 11 && id.starts_with('r') && id[1..].bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "{id}");
    // The name is trimmed when the routine is cleaned (create passes it as given).
    assert_eq!(v["name"], "Morning round");
    assert_eq!((v["approved"].clone(), v["on"].clone(), v["starts"].clone()), (json!(false), json!(false), json!("when you press Run now")));
    let dir = h.root.join("home/inn/bob/routines");
    assert_eq!(read(dir.join(format!("{id}.json")))["nodes"], json!([{ "id": "n1", "kind": "trigger.manual", "x": 80, "y": 120, "f": {} }]));
    assert!(dir.join(format!("versions/{id}/1.json")).is_file());
    let book = std::fs::read_to_string(h.root.join("home/inn/logbook.md")).unwrap();
    assert!(book.contains("| routines | new routine \"Morning round\" (your click)"), "{book}");
    // An empty name is "New routine"; the list has both, by name.
    let r = post(&h.brain, json!({ "create": "" }));
    assert_eq!(r.body["routine"]["name"], "New routine");
    let names: Vec<Value> = r.body["list"].as_array().unwrap().iter().map(|v| v["name"].clone()).collect();
    assert_eq!(names, vec![json!("Morning round"), json!("New routine")]);
    assert_eq!(get(&h.brain, "/api/routines?brief=1").body, json!({ "on": true, "count": 2 }));
}

/// A routine saved from Bob comes in under a new id, marked as from a file, off; a file that is too big or isn't JSON
/// is refused as Node refuses it; an n8n workflow is not ported (501), and nothing is written for it.
#[test]
fn a_saved_routine_or_an_n8n_workflow_comes_in() {
    let h = home("bring");
    let saved = json!({ "bobRoutine": 1, "id": "theirs", "name": "Shared", "nodes": [{ "id": "n1", "kind": "trigger.manual" }, { "id": "n2", "kind": "out.tap", "f": { "text": "Hi" } }], "wires": [{ "from": "n1", "out": "then", "to": "n2" }] });
    let r = post(&h.brain, json!({ "bringIn": format!("\u{feff}{saved}") }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["report"], Value::Null);
    let v = &r.body["routine"];
    assert_ne!(v["id"], "theirs");
    assert_eq!((v["from"].clone(), v["approved"].clone(), v["lines"][1]["text"].clone()), (json!("file"), json!(false), json!("Taps you on the shoulder")));
    let book = std::fs::read_to_string(h.root.join("home/inn/logbook.md")).unwrap();
    assert!(book.contains("| routines | routine \"Shared\" brought in from a file (off, needs your OK)"), "{book}");
    assert!(book.contains("| routines | routine brought in: \"Shared\" (your click)"), "{book}");
    // An object works as well as its text.
    assert_eq!(post(&h.brain, json!({ "bringIn": saved })).status, 200);
    assert_eq!(post(&h.brain, json!({ "bringIn": "{ nope" })).body, json!({ "error": "That file isn't a routine or an n8n workflow (it isn't JSON)." }));
    assert_eq!(post(&h.brain, json!({ "bringIn": "x".repeat(900 * 1024 + 1) })).body, json!({ "error": "That file is too big to be a routine." }));
    // An n8n workflow (tests/n8n_import.rs has the mapping): saved switched off, needing an OK, with its report.
    let step = |name: &str, kind: &str, p: Value| json!({ "name": name, "type": format!("n8n-nodes-base.{kind}"), "typeVersion": 4, "position": [0, 0], "parameters": p, "credentials": { "x": { "name": "my key" } } });
    let go = |to: &str| json!({ "main": [[{ "node": to, "type": "main", "index": 0 }]] });
    let flow = json!({
        "name": "Page check",
        "nodes": [step("Go", "manualTrigger", json!({})), step("Read", "httpRequest", json!({ "url": "https://example.com" })), step("Daily", "scheduleTrigger", json!({}))],
        "connections": { "Go": go("Read"), "Daily": go("Read") }
    });
    let r = post(&h.brain, json!({ "bringIn": flow.to_string() }));
    assert_eq!(r.status, 200, "{}", r.body);
    let v = &r.body["routine"];
    assert_eq!((v["name"].clone(), v["from"].clone(), v["on"].clone(), v["approved"].clone(), v["problems"].clone()), (json!("Page check"), json!("n8n"), json!(false), json!(false), json!([])));
    assert!(v["what"].as_str().unwrap().starts_with("Imported from n8n on ") && !v.to_string().contains("my key"), "{v}");
    assert_eq!((r.body["report"]["start"].clone(), r.body["report"]["starts"].clone(), r.body["report"]["kept"].clone()), (json!("Daily"), json!(["Daily", "Go"]), json!(1)));
    // Another of its starts can be picked.
    let r = post(&h.brain, json!({ "bringIn": flow, "start": "Go" }));
    assert_eq!(r.body["report"]["start"], "Go");
    assert!(r.body["routine"]["nodes"].as_array().unwrap().iter().any(|n| n["kind"] == "trigger.manual"));
    let book = std::fs::read_to_string(h.root.join("home/inn/logbook.md")).unwrap();
    assert!(book.contains("| routines | n8n workflow \"Page check\" brought in: 1 of 1 steps came across, 0 to fix (off, needs your OK)"), "{book}");
    let before = std::fs::read_dir(h.root.join("home/inn/bob/routines")).unwrap().count();
    assert_eq!(post(&h.brain, json!({ "bringIn": "{\"a\":1}" })).body, json!({ "error": "That isn't an n8n workflow (it has no \"nodes\")." }));
    assert_eq!(std::fs::read_dir(h.root.join("home/inn/bob/routines")).unwrap().count(), before);
}

/// Run now and Test need Bob's tool runner: 501 by name, before anything is looked at. From another computer only
/// switching one off, Run now and Stop are let through.
#[test]
fn running_is_not_ported_and_other_computers_may_only_switch_off() {
    let h = home("run");
    let id = post(&h.brain, json!({ "create": "R" })).body["routine"]["id"].as_str().unwrap().to_string();
    for body in [json!({ "runNow": id }), json!({ "test": id }), json!({ "runNow": "nope" })] {
        assert_eq!(post(&h.brain, body.clone()).status, 501, "{body}");
    }
    // An earlier key wins, as in Node's chain: stop comes before runNow.
    assert_eq!(post(&h.brain, json!({ "stop": id, "runNow": id })).body["stopped"], false);
    let r = find(&["routines".to_string()], "POST", "/api/routines").unwrap();
    let remote = |body: Value| {
        let mut c = Call::post("/api/routines", body);
        c.local = false;
        (r.handle)(&h.brain, &c)
    };
    assert_eq!(remote(json!({ "create": "x" })).status, 403);
    assert_eq!(remote(json!({ "id": id, "on": true })).status, 403);
    assert_eq!(remote(json!({ "id": id, "on": false })).status, 200);
    assert_eq!(remote(json!({ "stop": id })).status, 200);
    assert_eq!(remote(json!({ "runNow": id })).status, 501);
}

/// Reading a routine's runs keeps the newest 50 and deletes the rest, as Node does on every read; a run file with no
/// steps makes Node's list fail, and so it does here.
#[test]
fn reading_runs_keeps_the_newest_fifty() {
    let h = home("runs");
    let id = post(&h.brain, json!({ "create": "R" })).body["routine"]["id"].as_str().unwrap().to_string();
    let runs = h.root.join(format!("home/inn/bob/routines/runs/{id}"));
    std::fs::create_dir_all(&runs).unwrap();
    for i in 0..53u64 {
        let at = 1_764_000_000_000 + i;
        std::fs::write(runs.join(format!("{at}-0000000{}.json", i % 10)), json!({ "id": format!("run{i}"), "startedAt": at, "status": "done", "steps": [1, 2] }).to_string()).unwrap();
    }
    let r = get(&h.brain, &format!("/api/routines?id={id}"));
    assert_eq!(r.status, 200, "{}", r.body);
    let list = r.body["runs"].as_array().unwrap();
    assert_eq!((list.len(), list[0].clone()), (50, json!({ "id": "run52", "startedAt": 1_764_000_000_052u64, "status": "done", "steps": 2 })));
    assert_eq!(std::fs::read_dir(&runs).unwrap().count(), 50);
    assert_eq!(get(&h.brain, &format!("/api/routines?id={id}&run=run2")).status, 404);
    assert_eq!(get(&h.brain, &format!("/api/routines?id={id}&run=run40")).body["steps"], json!([1, 2]));
    std::fs::write(runs.join("1765000000000-ffffffff.json"), r#"{ "id": "odd", "status": "done" }"#).unwrap();
    assert_eq!(get(&h.brain, &format!("/api/routines?id={id}")).status, 500);
}
