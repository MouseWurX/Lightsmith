// Stop everything on the Hands page (POST /api/hands/stop-all, hands.js stopEverything) and the Schedules list
// (GET/POST /api/hands/schedules), on a test home.
use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply, ROUTES};
use serde_json::{json, Value};
use std::path::Path;

fn brain_at(root: &Path) -> Brain {
    let home = root.join("home");
    let p = |x: &Path| x.to_string_lossy().into_owned();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(p(&root.join("config.json"))),
        "BOB_AGENT_DIR" => Some(p(&home)),
        _ => None,
    })
    .unwrap();
    Brain::with_machine(h, Machine { home_dir: home, ..Machine::test() })
}

fn call(b: &Brain, method: &str, path: &str, body: Value) -> Reply {
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let r = find(&groups, method, path).expect("a ported route");
    let c = if method == "GET" { Call::get(path) } else { Call::post(path, body) };
    (r.handle)(b, &c)
}

fn settings(root: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(root.join("home").join("inn").join("bob").join("settings.json")).unwrap()).unwrap()
}

#[test]
fn stop_everything_switches_hands_off_and_asks_again() {
    let root = std::env::temp_dir().join(format!("ls-hands-stop-{}", std::process::id()));
    let bob = root.join("home").join("inn").join("bob");
    std::fs::create_dir_all(&bob).unwrap();
    std::fs::write(bob.join("settings.json"), json!({ "hands": { "enabled": true, "free": true, "mcp": { "on": true }, "browser": { "on": true } } }).to_string()).unwrap();
    let b = brain_at(&root);
    let r = call(&b, "POST", "/api/hands/stop-all", json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["stopped"], 0);
    let h = &settings(&root)["hands"];
    assert_eq!(h["enabled"], false);
    assert_eq!(h["free"], false);
    // The Hands' own switches stay as they were, for when Hands come back on.
    assert_eq!(h["mcp"]["on"], true);
    // The Schedules list answers, empty, with the Hand off.
    let s = call(&b, "GET", "/api/hands/schedules", Value::Null);
    assert_eq!(s.body["on"], false);
    assert_eq!(s.body["list"], json!([]));
    let _ = std::fs::remove_dir_all(&root);
}
