// Run lineage and the lesson ledger (GET /api/lab/lineage) on a made-up Lab folder in a temp home: two lesson sets
// (one scored by the lesson filter and marked never-train), a scrub run that made the second set from the first, a
// training run on the second set from a parent model, and a rented run with its cost. Nothing outside the temp home
// is read, and the folder is removed when the test ends.

use lightsmith_brain::{find, Brain, Call, Home, Machine, ROUTES};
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
    let root = std::env::temp_dir().join(format!("ls-lineage-{tag}-{}", std::process::id()));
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

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn get(b: &Brain, path: &str) -> Value {
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let r = find(&groups, "GET", path).expect("a route");
    let rep = (r.handle)(b, &Call::get(path));
    assert_eq!(rep.status, 200, "{}", rep.body);
    rep.body
}

#[test]
fn lineage_and_ledger_from_the_lab_files() {
    let h = home("full");
    let lab = lightsmith_brain::lab::lab_dir(&h.brain.cfg());
    let lessons = lab.join("lessons");
    let raw = lessons.join("coding");
    let scrubbed = lessons.join("coding-scrub");
    let lines: String = (0..30).map(|i| format!("{{\"q\":\"job {i}\"}}\n")).collect();
    write(&raw.join("lessons.jsonl"), &lines);
    write(&raw.join("write.json"), r#"{"name":"Coding","done":true}"#);
    write(&scrubbed.join("lessons.jsonl"), &lines);
    write(&scrubbed.join("write.json"), r#"{"name":"Coding, scrubbed","done":true}"#);
    write(&scrubbed.join("filter.json"), r#"{"passed":20,"failed":4,"unscored":6,"total":30,"rulesReady":false}"#);
    write(&scrubbed.join("NEVER-TRAIN"), "Poisoned.\n");

    // The ids the runs recorded: the scrubbed set's real id when the training run started, the raw set's an old one.
    let scrub_id = lightsmith_brain::lab_steps::content_id(&scrubbed).unwrap();
    let raw_old = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    let dir = |p: &Path| p.to_string_lossy().into_owned();
    write(
        &lab.join("runs").join("run-1").join("run.json"),
        &json!({ "id": "run-1", "step": "pii-scrub", "name": "PII scrub", "state": "done", "started": "2026-12-01T10:00:00.000Z", "ended": "2026-12-01T10:05:00.000Z",
                 "settings": { "set": "coding" }, "inputs": [{ "kind": "lessons", "path": dir(&raw), "id": raw_old }],
                 "outputs": [{ "kind": "lessons", "path": dir(&scrubbed), "id": scrub_id }], "scores": {}, "cost": null })
        .to_string(),
    );
    write(
        &lab.join("runs").join("run-2").join("run.json"),
        &json!({ "id": "run-2", "step": "lora", "name": "LoRA", "state": "done", "started": "2026-12-02T10:00:00.000Z", "ended": "2026-12-02T12:00:00.000Z",
                 "settings": { "method": "qlora" }, "inputs": [{ "kind": "brain", "path": "C:\\models\\qwen3-4b-q8.gguf", "id": "sha256:b" }, { "kind": "lessons", "path": dir(&scrubbed), "id": scrub_id }],
                 "outputs": [], "scores": {}, "cost": { "usd": 1.25, "card": "A100", "hours": 2 } })
        .to_string(),
    );
    write(
        &lab.join("runs").join("run-3").join("run.json"),
        &json!({ "id": "run-3", "step": "distillation", "name": "Distillation", "state": "done", "started": "2026-12-03T10:00:00.000Z",
                 "settings": { "model": "/m/qwen3-4b-cut.gguf" }, "inputs": [{ "kind": "lessons", "path": dir(&scrubbed), "id": scrub_id }], "outputs": [], "scores": {}, "cost": null })
        .to_string(),
    );
    write(
        &lab.join("index.json"),
        &json!({ "items": [{ "id": scrub_id, "kind": "lessons", "path": dir(&scrubbed), "run": "run-1", "step": "pii-scrub", "parents": [raw_old] }] }).to_string(),
    );

    let v = get(&h.brain, "/api/lab/lineage");
    assert!(!v.to_string().contains(&*h.root.to_string_lossy()), "no paths leave the route: {v}");

    let r2 = &v["runs"]["run-2"];
    assert_eq!(r2["parent"], json!({ "name": "qwen3-4b-q8.gguf", "id": "sha256:b" }));
    assert_eq!(r2["method"]["stage"], "train");
    assert_eq!(r2["method"]["role"], "training");
    assert_eq!(r2["method"]["how"], "qlora");
    assert_eq!(r2["cost"], json!({ "usd": 1.25, "card": "A100", "hours": 2 }));
    assert_eq!(r2["lessons"][0]["name"], "Coding, scrubbed");
    assert_eq!(r2["lessons"][0]["id"], json!(scrub_id));
    assert_eq!(r2["lessons"][0]["changed"], false);
    assert_eq!(r2["lessons"][0]["neverTrain"], true);
    assert_eq!(r2["madeFrom"][0]["run"], "run-1");
    assert_eq!(r2["madeFrom"][0]["stepName"], "PII scrub");

    // A heal step, its parent named in the settings; a here-only step with no cost is free; a changed set says so.
    assert_eq!(v["runs"]["run-3"]["method"]["role"], "healing");
    assert_eq!(v["runs"]["run-3"]["parent"]["name"], "qwen3-4b-cut.gguf");
    assert_eq!(v["runs"]["run-1"]["cost"], json!({ "free": true }));
    assert_eq!(v["runs"]["run-1"]["lessons"][0]["changed"], true);

    let sets = v["sets"].as_array().unwrap();
    let by = |id: &str| sets.iter().find(|s| s["id"] == id).unwrap().clone();
    let raw_row = by("coding");
    let sc = by("coding-scrub");
    assert_eq!(raw_row["scored"], false);
    assert_eq!(raw_row["passed"], Value::Null);
    assert_eq!(raw_row["runs"], json!({ "training": 0, "healing": 0, "other": 1 }));
    assert_eq!(sc["scored"], true);
    assert_eq!((sc["passed"].clone(), sc["failed"].clone(), sc["unscored"].clone()), (json!(20), json!(4), json!(6)));
    assert_eq!(sc["neverTrain"], true);
    assert_eq!(sc["runs"], json!({ "training": 1, "healing": 1, "other": 0 }));
    let split = sc["split"]["training"].as_u64().unwrap() + sc["split"]["healing"].as_u64().unwrap();
    assert_eq!(split, 30);
    assert_eq!(sc["split"], raw_row["split"], "the same lessons split the same way in any set");
    assert_eq!(sc["hash"], json!(scrub_id));
}

#[test]
fn an_empty_lab_answers_empty() {
    let h = home("empty");
    let v = get(&h.brain, "/api/lab/lineage");
    assert_eq!(v["runs"], json!({}));
    assert_eq!(v["sets"], json!([]));
    assert!(v["splitRule"].as_str().unwrap().contains("third"));
}
