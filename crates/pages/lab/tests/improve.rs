//! Self-improvement against the fake brain: a run is scheduled by hand, a finding is answered, a skill is left out, an
//! older version comes back, and a refusal is shown in words.
mod support;
use lightsmith_page_lab::tools::improve::Improve;
use lightsmith_page_lab::kit::Tool;
use serde_json::json;
use support::*;

#[test]
fn a_run_is_scheduled_and_a_finding_answered() {
    let mut h = ToolHarness::new(Improve::default());
    h.brain.on("GET", "/api/improve", improve_view(false));
    h.load();
    h.settle();
    h.frame();
    assert_eq!((h.tool.day.as_str(), h.tool.from.as_str(), h.tool.to.as_str()), ("1", "2", "8"), "tomorrow, 2 to 8, only suggested");
    assert!(h.brain.calls("POST", "/api/improve/schedule").is_empty());
    h.brain.on("POST", "/api/improve/schedule", json!({ "ok": true }));
    h.brain.on("GET", "/api/improve", improve_view(true));
    h.with(|t, net| t.schedule_run(net));
    h.settle();
    h.frame();
    assert_eq!(h.brain.calls("POST", "/api/improve/schedule")[0].body, json!({ "days": 1, "from": 2, "to": 8 }));
    assert_eq!(h.tool.info["job"]["state"], "running");

    h.with(|t, net| t.reply("schedule", Ok(json!({ "ok": false, "why": "A run is already scheduled. Cancel it first." })), net));
    assert_eq!(h.tool.msg, "A run is already scheduled. Cancel it first.");
    h.frame();
    // No queue on this computer: the page still draws.
    h.tool.info["queue"] = json!(false);
    h.tool.info["job"] = json!(null);
    h.frame();
}
