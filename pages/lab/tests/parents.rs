//! Teach with parents against the fake brain: the plan it sends, that Start waits for a good check, and what a finished
//! run says. A picture of it is ignored by default:
//!   SHOTS=out-dir cargo test --release -p lightsmith-page-lab --test parents -- --ignored
mod support;
use lightsmith_page_lab::tools::overview;
use lightsmith_page_lab::tools::parents::{Parent, Parents};
use serde_json::{json, Value};
use support::*;

fn view(allowed: bool) -> Value {
    json!({
        "allowed": allowed, "spend": [2, 5, 20, 50],
        "agents": [
            { "id": "own", "name": "Qwen 4 35B (loaded now)", "kind": "own", "pay": "free", "ready": true, "teachOk": true },
            { "id": "minimax", "name": "MiniMax M4", "kind": "service", "pay": "by the answer", "ready": false, "why": "Save a MiniMax key first, in Settings, Keys.", "teachOk": true },
            { "id": "rental:abc123", "name": "Big one (rented, OpenRouter)", "kind": "rental", "pay": "by the answer", "ready": true, "teachOk": true },
            { "id": "head:anthropic", "name": "Claude (cloud helper)", "kind": "head", "pay": "by the answer", "ready": false, "teachOk": false, "teachWhy": "Claude can't teach." }
        ],
        "groups": [ { "id": "code", "label": "Code", "jobs": 8 }, { "id": "lookup", "label": "Looking things up", "jobs": 8 }, { "id": "chat", "label": "Plain chat", "jobs": 0 } ]
    })
}

fn harness() -> ToolHarness<Parents> {
    let mut h = ToolHarness::new(Parents::default());
    h.brain.on("GET", "/api/lab/council", view(false));
    h.load();
    h
}

#[test]
fn a_run_is_checked_allowed_and_started() {
    let mut h = harness();
    h.frame();
    let plan = h.tool.plan();
    assert_eq!(plan, json!({ "child": { "who": "own" }, "groups": ["code", "lookup"], "answers": 4, "cap": 5, "parents": [{ "who": "minimax", "name": "MiniMax M4", "jobs": ["code", "lookup"], "role": "judge" }] }));
    h.brain.on("POST", "/api/lab/council/check", json!({ "ok": false, "problems": ["Turn on the switch first."], "notes": ["16 jobs."], "cost": 0.1 }));
    h.with(|t, net| t.check(net));
    h.settle();
    assert!(h.tool.found["ok"] == false);
    h.frame();

    // The switch checks again, and Start sends the same plan.
    h.brain.on("POST", "/api/lab/council/allow", json!({ "allowed": true }));
    h.brain.on("POST", "/api/lab/council/check", json!({ "ok": true, "problems": [], "notes": [], "cost": 0.1 }));
    h.with(|t, net| t.allow(net, true));
    h.settle();
    assert_eq!(h.brain.calls("POST", "/api/lab/council/allow")[0].body, json!({ "on": true }));
    assert!(h.tool.found["ok"] == true);
    h.frame();
    h.brain.on("POST", "/api/lab/council/start", json!({ "started": { "id": "lab-1" } }));
    h.with(|t, net| t.start(net));
    h.settle();
    assert_eq!(h.brain.calls("POST", "/api/lab/council/start")[0].body, json!({ "plan": plan }));
    assert!(h.tool.started && h.tool.found.is_null());
    h.brain.fail("POST", "/api/lab/council/start", 400, "The Lab is already busy with a job.");
    h.with(|t, net| t.start(net));
    h.settle();
    assert!(h.tool.msg.contains("busy"));
    h.frame();
}

#[test]
fn a_free_plan_sends_no_limit_and_a_checker_ranks_nothing() {
    let mut h = harness();
    h.tool.child = "address".into();
    h.tool.child_url = "http://127.0.0.1:8081/v1".into();
    h.tool.parents = vec![
        Parent { who: "own".into(), jobs: vec!["code".into(), "lookup".into()], ..Default::default() },
        Parent { who: "address".into(), url: "http://127.0.0.1:8082/v1".into(), jobs: vec!["code".into()], check: true, ..Default::default() },
    ];
    h.frame();
    let p = h.tool.plan();
    assert!(!h.tool.costs() && p["cap"] == 0);
    assert_eq!((&p["parents"][1]["jobs"], &p["parents"][1]["role"]), (&json!([]), &json!("check")));
}

#[test]
fn a_finished_run_says_what_it_made() {
    let run = json!({ "kind": "council", "fromName": "Qwen 4", "state": "done", "report": { "pairs": 12, "marked": 30, "done": 14, "jobs": 16, "skipped": 2, "cost": 0.4, "ended": "",
        "byGroup": { "code": { "passed": 20, "answers": 32 } }, "byParent": { "MiniMax M4": { "asked": 14, "failed": 1, "why": "its reply had no scores in it" } } } });
    let l = overview::report_lines(&run);
    assert!(l[0].starts_with("Graded 14 of 16 jobs: 12 better-or-worse pairs and 30 marked answers, 2 jobs skipped. Spent $0.40."), "{l:?}");
    assert_eq!(l[1], "Code: 20 of 32 answers passed their check.");
    assert!(l[2].contains("1 of 14 times"));
    assert_eq!(overview::kind_line(&run), "Qwen 4 taught with parents");
}
