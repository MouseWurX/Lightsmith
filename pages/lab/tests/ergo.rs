//! Amazon Ergo in the Forge form (Lightsmith, 7 Dec 2026), against the fake brain: the Ergo card shows only when the
//! plan check says the model is Ergo, "Measure the experts only" is off until ticked and is sent with the form, and the
//! purchase card says how many cards the run rents.
mod support;
use lightsmith_page_lab::tools::forge::Forge;
use serde_json::{json, Value};
use support::*;

fn harness(ergo: Option<Value>) -> ToolHarness<Forge> {
    let mut h = ToolHarness::new(Forge::default());
    h.brain.on("GET", "/api/lab/forge", json!({ "found": true, "looked": [], "allowed": false, "hasKey": true, "live": null, "saved": [], "plans": [ { "id": "bobert", "rungs": [] } ],
        "methods": [], "leftOut": [], "runs": [], "brains": [], "keepFiles": [], "skills": [], "lessonSets": [] }));
    h.brain.on("GET", "/api/lab/protocol", json!({ "pairs": [] }));
    h.brain.on("GET", "/api/lab/train-families", json!({ "supportFound": false, "ways": [], "families": [], "full": {} }));
    let mut check = json!({ "problems": [], "hours": 15, "text": "{}", "notes": [] });
    if let Some(e) = ergo { check["ergo"] = e; }
    h.brain.on("POST", "/api/lab/forge/plan", check);
    h.load();
    h
}

#[test]
fn the_ergo_card_shows_only_for_ergo_and_sends_measure() {
    let mut h = harness(None);
    h.with(|t, n| t.recheck(n));
    assert!(h.tool.check.get("ergo").is_none());
    h.frame();
    let mut h = harness(Some(json!({ "cards": 8, "card": "141", "perHour": 40, "maxKeep": 104, "measure": false })));
    h.with(|t, n| t.recheck(n));
    let f = h.brain.calls("POST", "/api/lab/forge/plan").last().unwrap().body["form"].clone();
    assert_eq!(f["ergo"], json!({ "measure": false }), "off by default");
    assert_eq!(h.tool.check["ergo"]["maxKeep"], 104);
    h.frame();
    h.tool.form.ergo_measure = true;
    h.with(|t, n| t.recheck(n));
    let f = h.brain.calls("POST", "/api/lab/forge/plan").last().unwrap().body["form"].clone();
    assert_eq!(f["ergo"], json!({ "measure": true }));
}

#[test]
fn the_purchase_card_says_ergo_rents_eight_cards() {
    let mut h = harness(None);
    h.brain.on("POST", "/api/lab/forge/card", json!({ "id": "wicked", "brains": [], "quants": "Q4_K_M", "cards": ["NVIDIA H200"], "hours": 20, "dollars": 900, "volume": 0, "problems": [],
        "ergo": { "cards": 8, "card": "141", "perHour": 40, "maxKeep": 104, "measure": true } }));
    h.with(|t, n| t.show_card(n, "wicked"));
    assert_eq!(h.tool.buy["ergo"]["cards"], 8);
    h.frame();
}
