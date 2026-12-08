//! Make a brain's WickBook job card against the fake brain: its own plan route, the "Speed first" switch (off by
//! default, from the recipe's settings) in the form it sends, and a finished run's line.
mod support;
use lightsmith_page_lab::tools::build::Build;
use serde_json::{json, Value};
use support::*;

fn plan(ready: bool) -> Value {
    let spec = json!({ "id": "wickbook", "ready": ready, "version": "2026-12-07", "lessons": "required", "card": true, "notes": [], "source": "built-in",
        "waiting": "The WickBook coder (lab_wickbook.py) comes from the Models project and is not in the Lab yet.",
        "settings": [
            { "id": "bits", "label": "Bits a weight", "kind": "choice", "value": "2.0625", "hint": "", "choices": [{ "id": "2.0625", "label": "2.06 bits" }, { "id": "3", "label": "3 bits" }] },
            { "id": "speedFirst", "label": "Speed first", "kind": "switch", "value": false, "hint": "Only the widths the fast kernel runs." }
        ] });
    json!({ "problems": if ready { json!([]) } else { json!([spec["waiting"]]) }, "notes": [], "name": "Qwen3.5 4B WickBook", "spec": spec,
            "steps": [{ "id": "wickbook", "label": "Code the parts with WickBook" }], "sizeGB": 8.4, "params": 4021000000.0, "args": [] })
}

fn build(ready: bool) -> ToolHarness<Build> {
    let mut h = ToolHarness::new(Build::default());
    let mut v = lab_view();
    v["brains"][0]["facts"]["fullSize"] = json!(true);
    v["lessonSets"] = json!([{ "id": "mine", "name": "Mine", "count": 300 }]);
    v["runs"] = json!([{ "id": "b1", "kind": "wickbook", "name": "Qwen WickBook", "from": "Qwen3.5 4B", "state": "done", "sizeGB": 8.4, "notes": [],
        "report": { "wickbook": { "summary": ["2.06 bits a weight."] }, "sizeGB": 8.4, "folder": "wickbook/qwen-wickbook", "card": "README.md" } }]);
    h.lab = v;
    h.brain.on("GET", "/api/lab/measures", json!({ "measures": [] }));
    h.brain.on("GET", "/api/lab/recipes", json!({ "recipes": [] }));
    h.brain.on("POST", "/api/lab/wickbook/plan", plan(ready));
    h.brain.on("POST", "/api/lab/wickbook", json!({ "started": { "id": "b2", "kind": "wickbook" } }));
    h.load();
    h.frame();
    h
}

#[test]
fn wickbook_is_a_job_card_with_speed_first_off_by_default() {
    let mut h = build(false);
    h.with(|t, n| t.pick_job(n, "wickbook"));
    assert_eq!(h.tool.job, "wickbook");
    assert!(h.brain.calls("POST", "/api/lab/plan").is_empty(), "WickBook plans on its own route");
    let first = h.brain.calls("POST", "/api/lab/wickbook/plan").last().unwrap().body.clone();
    assert_eq!(first["form"]["settings"], json!({}), "nothing set: the recipe's default (off) holds");
    h.frame();
    h.tool.book.from = "qwen-35b".into();
    h.tool.book.lessons = "mine".into();
    h.tool.book.settings.insert("speedFirst".into(), json!(true));
    h.with(|t, n| t.book.replan(n));
    let last = h.brain.calls("POST", "/api/lab/wickbook/plan").last().unwrap().body.clone();
    assert_eq!(last["form"], json!({ "from": "qwen-35b", "name": "", "lessons": "mine", "settings": { "speedFirst": true } }));
    h.frame();
}

#[test]
fn wickbook_starts_with_the_same_form() {
    let mut h = build(true);
    h.with(|t, n| t.pick_job(n, "wickbook"));
    h.frame();
    h.tool.book.from = "qwen-35b".into();
    h.tool.book.settings.insert("speedFirst".into(), json!(true));
    h.with(|t, n| t.book.start(n, false));
    let s = h.brain.calls("POST", "/api/lab/wickbook");
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].body["form"]["settings"]["speedFirst"], true);
    assert_eq!(s[0].body["unload"], false);
    h.frame();
}
