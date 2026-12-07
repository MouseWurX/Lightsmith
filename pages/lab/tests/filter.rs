//! Dataset filter against the fake brain: what it loads, the bodies its actions send, and drawing with and without
//! a scored set.
mod support;
use lightsmith_page_lab::tools::filter::Filter;
use serde_json::{json, Value};
use support::*;

fn last(h: &FakeBrain, path: &str) -> Value {
    let c = h.calls("POST", path);
    assert!(!c.is_empty(), "no POST {path}");
    c.last().unwrap().body.clone()
}

fn scored() -> Value {
    json!({
        "sets": [{ "id": "web", "name": "Web lessons", "count": 3, "neverTrain": false }, { "id": "old", "name": "November", "count": 9, "neverTrain": true }],
        "checks": [{ "id": "tools", "label": "Clean tool calls", "ready": true, "note": "" }, { "id": "job", "label": "Job done well", "ready": false, "note": "Rule not added yet." }],
        "heldOutJobs": 0, "heldOutFile": "lab/guards/held-out.jsonl",
        "set": { "id": "web", "name": "Web lessons", "neverTrain": false, "neverTrainWhy": "" },
        "counts": { "total": 3, "passed": 1, "failed": 1, "unscored": 1, "heldOut": 0, "right": 1, "wrong": 0 },
        "show": "unreviewed", "found": 2, "from": 0,
        "lessons": [
            { "key": "b", "job": "tools", "ask": "Read my notes", "answer": "Done.", "tools": ["read_file"], "state": "failed", "mark": "", "reasons": ["Clean tool calls: Calls read_file, which its tool list doesn't offer."], "heldOut": false },
            { "key": "c", "job": "tools", "ask": "Say hello", "answer": "", "tools": [], "state": "unscored", "mark": "", "reasons": [], "heldOut": false }
        ]
    })
}

#[test]
fn loads_the_sets_then_opens_one() {
    let mut h = ToolHarness::new(Filter::default());
    h.brain.on("POST", "/api/lab/filter", json!({ "sets": [], "checks": [], "heldOutJobs": 0 }));
    h.load(); h.frame();
    assert_eq!(last(&h.brain, "/api/lab/filter"), json!({ "show": "unreviewed", "from": 0, "limit": 20 }));
    h.brain.on("POST", "/api/lab/filter", scored());
    h.with(|t, n| t.open(n, "web"));
    assert_eq!(last(&h.brain, "/api/lab/filter")["id"], "web");
    h.frame();
    assert_eq!(h.tool.view["counts"]["failed"], 1);
}

#[test]
fn marks_and_the_never_train_switch_send_their_bodies() {
    let mut h = ToolHarness::new(Filter::default());
    h.brain.on("POST", "/api/lab/filter", scored());
    h.with(|t, n| t.open(n, "web"));
    h.frame();
    h.tool.why.insert("b".into(), "made-up tool".into());
    h.with(|t, n| t.mark(n, "b", "wrong"));
    assert_eq!(last(&h.brain, "/api/lab/filter/mark"), json!({ "id": "web", "key": "b", "mark": "wrong", "why": "made-up tool" }));
    h.tool.never_why = " poisoned ".into();
    h.with(|t, n| t.never_train(n, true));
    assert_eq!(last(&h.brain, "/api/lab/filter/never-train"), json!({ "id": "web", "on": true, "why": "poisoned" }));
    h.with(|t, n| t.set_show(n, "failed"));
    assert_eq!(last(&h.brain, "/api/lab/filter")["show"], "failed");
    h.frame();
}

#[test]
fn an_error_draws_without_a_panic() {
    let mut h = ToolHarness::new(Filter::default());
    h.brain.fail("POST", "/api/lab/filter", 404, "no route");
    h.load(); h.frame();
    assert!(!h.tool.msg.is_empty());
}
