//! Fit a big model against the fake brain: check, start, the unload question, resume, a finished job's words and the
//! adapter slot.
mod support;
use lightsmith_page_lab::tools::fit::{self, Fit};
use lightsmith_page_lab::tools::overview;
use serde_json::{json, Value};
use support::*;

fn report() -> Value {
    json!({ "rows": [
        { "arm": "Rerouting off", "of": 8, "passed": 8, "looped": 0, "write": 4.25, "read": 90.4, "same": null, "compared": null, "errors": [], "standins": null },
        { "arm": "Rerouting on", "of": 8, "passed": 7, "looped": 1, "write": 9.0, "read": 120.0, "same": 5, "compared": 8, "errors": [], "standins": 2.4 },
        { "arm": "Rerouting on, healed", "skipped": "No adapter: the heal found nothing worth changing." }
    ], "heal": { "layers": 3, "tried": 10, "kept": 4, "real": 6, "why": null } })
}

fn harness() -> ToolHarness<Fit> {
    let mut h = ToolHarness::new(Fit::default());
    h.brain.on("GET", "/api/lab/fit", json!({
        "brains": [{ "id": "big", "name": "Big one" }, { "id": "small", "name": "Small one" }],
        "jobs": [{ "id": "a1", "brain": "Big one", "model": "big", "state": "stopped", "error": "You stopped it.", "where": "drive", "report": report() }],
        "slots": { "big": { "adapter": { "file": "/lab/big.heal-a1.gguf", "scale": 1 }, "adapters": [{ "file": "/lab/big.heal-a1.gguf", "name": "big.heal-a1.gguf", "layers": 3, "experts": 4 }], "stream": false }, "small": { "adapter": null, "adapters": [], "stream": false } }
    }));
    h.load();
    h.settle();
    h
}

#[test]
fn a_model_is_checked_started_and_a_stopped_job_resumed() {
    let mut h = harness();
    h.frame();
    h.tool.model = "big".into();
    h.brain.on("POST", "/api/lab/fit/check", json!({ "ok": true, "problems": [], "minutes": 150, "plan": { "where": "drive", "why": "It is bigger than the card and memory together.", "tableGB": 11.5 } }));
    h.with(|t, net| t.check(net));
    h.settle();
    h.frame();
    h.brain.on("POST", "/api/lab/fit/start", json!({ "needUnload": true, "names": ["Qwen"] }));
    h.with(|t, net| t.start(net, false));
    h.settle();
    assert_eq!(h.tool.ask_unload, Some((vec!["Qwen".into()], String::new())));
    h.frame();
    h.brain.on("POST", "/api/lab/fit/start", json!({ "started": { "id": "lab-1" } }));
    h.with(|t, net| t.start(net, true));
    h.settle();
    assert_eq!(h.brain.calls("POST", "/api/lab/fit/start").last().unwrap().body, json!({ "brain": "big", "rank": 8, "strength": 0.25, "unload": true }));
    assert!(h.tool.ask_unload.is_none() && h.tool.found.is_null());

    h.brain.on("POST", "/api/lab/fit/resume", json!({ "needUnload": true, "names": ["Qwen"] }));
    h.with(|t, net| t.resume(net, "a1", false));
    h.settle();
    assert_eq!(h.tool.ask_unload, Some((vec!["Qwen".into()], "a1".into())), "the answer goes on with the same job");
    h.brain.fail("POST", "/api/lab/fit/resume", 400, "Its model isn't on this computer any more.");
    h.with(|t, net| t.resume(net, "a1", true));
    h.settle();
    assert!(h.tool.msg.contains("isn't on this computer"));
    h.frame();
}

#[test]
fn the_adapter_slot_and_the_drive() {
    let mut h = harness();
    for (path, _) in [("/api/lab/fit/adapter", 0), ("/api/lab/fit/stream", 0)] { h.brain.on("POST", path, json!({ "slot": {} })); }
    h.with(|t, net| { t.use_adapter(net, "big", "/lab/big.heal-a1.gguf", 0.5000001); });
    h.settle();
    h.with(|t, net| t.stream(net, "big", true));
    h.settle();
    assert_eq!(h.brain.calls("POST", "/api/lab/fit/adapter")[0].body, json!({ "model": "big", "file": "/lab/big.heal-a1.gguf", "scale": 0.5 }));
    assert_eq!(h.brain.calls("POST", "/api/lab/fit/stream")[0].body, json!({ "model": "big", "on": true }));
    h.frame();
}

#[test]
fn a_finished_job_in_words() {
    let t = fit::rows(&report());
    assert_eq!(t[0], ["Rerouting off", "8 of 8", "-", "4.2", "90", "-"]);
    assert_eq!(t[1], ["Rerouting on", "7 of 8 (1 repeated itself)", "5 of 8", "9.0", "120", "2.40"]);
    let n = fit::notes(&report());
    assert!(n[0].starts_with("Heal: 4 of 10 stand-ins got better, in 3 layers, 6 of them") && n[1].contains("No adapter"), "{n:?}");
    let run = json!({ "kind": "fit", "fromName": "Big one", "from": "big", "state": "done", "report": report() });
    assert_eq!(overview::kind_line(&run), "Big one fitted to this computer");
    assert_eq!(overview::report_lines(&run)[1], "Rerouting on: 7 of 8 right, 9.0 tokens a second.");
}
