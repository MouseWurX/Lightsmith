//! Rented jobs against the fake brain: the linked model and GPU picks, check and rent, a cut's pick, a chat with marks.
mod support;
use lightsmith_page_lab::tools::rent::{self, Rent};
use serde_json::{json, Value};
use support::*;

fn view(jobs: Value) -> Value {
    json!({
        "allowed": true, "hasRunpod": true, "hasHf": true, "jobs": jobs, "spend": [2, 5, 20, 50], "levels": ["Q8_0", "Q4_K_M"], "sets": [{ "id": "s1", "name": "Mine", "count": 40 }],
        "gpus": [{ "id": "H100", "name": "H100, 80 GB", "gb": 80, "perHour": 2.69 }, { "id": "A5000", "name": "A5000, 24 GB", "gb": 24, "perHour": 0.27 }, { "id": "A6000", "name": "A6000, 48 GB", "gb": 48, "perHour": 0.49 }],
        "picks": { "full": [{ "id": "f", "name": "Full", "repo": "big/Moe" }], "files": [{ "id": "a", "name": "Small", "repo": "run/S-GGUF", "file": "S.gguf", "bytes": 5e9 }, { "id": "b", "name": "Big", "repo": "run/B-GGUF", "file": "B.gguf", "bytes": 40e9 }] }
    })
}

fn harness(jobs: Value) -> ToolHarness<Rent> {
    let mut h = ToolHarness::new(Rent::default());
    h.brain.on("GET", "/api/lab/rent", view(jobs));
    h.load();
    h.frame();
    h
}

#[test]
fn the_model_and_the_gpu_grey_each_other_out() {
    let mut h = harness(json!([]));
    assert_eq!(h.tool.gpu, "A5000", "the cheapest is picked");
    h.tool.kind = "chat".into();
    assert_eq!(h.tool.model_no(5e9), "");
    assert!(h.tool.model_no(40e9).contains("more than the picked GPU has"));
    (h.tool.repo, h.tool.file, h.tool.bytes) = ("run/B-GGUF".into(), "B.gguf".into(), 40e9);
    let gpus = h.tool.view["gpus"].clone();
    assert!(h.tool.gpu_no(&gpus[1]).contains("about 45 GB") && h.tool.gpu_no(&gpus[2]).is_empty());
    h.frame();
    assert_eq!(h.tool.gpu, "A6000", "the cheapest that holds it");
    h.tool.others = true;
    assert_eq!(h.tool.job()["cards"], json!(["A6000", "H100"]));
}

#[test]
fn a_job_is_checked_and_rented_and_a_change_asks_for_a_new_check() {
    let mut h = harness(json!([]));
    (h.tool.repo, h.tool.name, h.tool.upload) = ("big/Moe".into(), "Moe".into(), "me/Moe-GGUF".into());
    h.brain.on("POST", "/api/lab/rent/check", json!({ "ok": false, "problems": ["Pick a lower limit."], "notes": [], "steps": [], "files": [] }));
    h.with(|t, net| t.check(net));
    h.frame();
    assert_eq!(h.tool.found["problems"][0], "Pick a lower limit.");
    assert!(h.tool.msg.is_empty());
    h.brain.on("POST", "/api/lab/rent/check", json!({ "ok": true, "problems": [], "notes": [], "steps": [{ "ok": true, "what": "Model: big/Moe" }], "files": [] }));
    h.with(|t, net| t.check(net));
    h.frame();
    assert_eq!(h.tool.found["ok"], true, "drawing alone changes nothing");
    h.brain.fail("POST", "/api/lab/rent/start", 400, "A rented job is already running. One at a time.");
    h.with(|t, net| t.start(net));
    assert!(h.tool.msg.contains("One at a time"));
    h.brain.on("POST", "/api/lab/rent/start", json!({ "started": "moe-1" }));
    h.with(|t, net| t.start(net));
    let sent = h.brain.calls("POST", "/api/lab/rent/start").last().unwrap().body.clone();
    assert_eq!(sent["job"], json!({ "kind": "quants", "source": { "repo": "big/Moe" }, "cards": ["A5000"], "cap_usd": 5, "name": "Moe", "upload": { "repo": "me/Moe-GGUF" }, "levels": ["Q4_K_M"], "imatrix": true, "keep_full": false }));
    assert!(h.tool.found.is_null() && h.tool.msg.is_empty());
    h.tool.kind = "cut".into();
    assert_eq!((&h.tool.job()["cut"], &h.tool.job()["wait_min"]), (&json!({ "keep": 64, "count_on": "general" }), &json!(60)));
    h.frame();
}

#[test]
fn a_cut_is_picked_and_a_lost_gpu_can_be_stopped() {
    let ready = json!([{ "name": "a.gguf", "bytes": 2e9 }]);
    let mut h = harness(json!([
        { "id": "c1", "job": { "kind": "cut", "name": "Cut" }, "running": true, "lost": false, "log": ["one", "two"], "live": { "state": "running", "phase": "waiting", "step": "Ready", "ready": ready, "canUpload": true, "picked": "", "cost": 1.5, "cap": 20 } },
        { "id": "c0", "job": { "kind": "cut", "name": "Old" }, "running": false, "lost": true, "log": [], "live": { "state": "failed", "podLeft": true, "step": "Stopped", "downloaded": ready } }
    ]));
    h.brain.fail("POST", "/api/lab/rent/pick", 400, "Make room, then pick Download again.");
    h.with(|t, net| t.tell(net, "pick", "c1", json!({ "pick": "download" })));
    assert!(h.tool.msg.contains("Make room"));
    h.with(|t, net| t.tell(net, "stop", "c0", json!({})));
    h.with(|t, net| t.tell(net, "use", "c0", json!({ "file": "a.gguf" })));
    assert_eq!(h.brain.calls("POST", "/api/lab/rent/pick")[0].body, json!({ "id": "c1", "pick": "download" }));
    assert_eq!(h.brain.calls("POST", "/api/lab/rent/stop")[0].body, json!({ "id": "c0" }));
    assert_eq!(h.brain.calls("POST", "/api/lab/rent/use")[0].body, json!({ "id": "c0", "file": "a.gguf" }));
    h.frame();
    assert_eq!(rent::progress_line(&json!({ "got": 1e9, "want": 4e9, "done": 1, "of": 3, "dlBytes": 5e8, "dlOf": 2e9, "tps": 61.25, "cost": 1.5, "cap": 20 })), "downloaded 1.0 GB of 4.0 GB, 1 of 3 done, 500 MB of 2.0 GB on this computer, 61.2 tokens a second, $1.50 of $20 spent");
    let n = h.brain.calls("GET", "/api/lab/rent").len();
    h.event(json!({ "type": "lab-rent", "id": "c1" }));
    assert_eq!(h.brain.calls("GET", "/api/lab/rent").len(), n + 1);
}

#[test]
fn a_chat_is_sent_shown_and_marked() {
    let mut h = harness(json!([{ "id": "t1", "job": { "kind": "chat", "name": "Talk" }, "running": true, "lost": false, "log": [], "live": { "state": "running", "phase": "ready", "step": "Ready to chat", "chatReady": true } }]));
    h.tool.talks.get_mut("t1").unwrap().input = " Hi ".into();
    h.brain.on("POST", "/api/lab/rent/chat", json!({ "text": "Hello.", "tps": 61.3 }));
    h.with(|t, net| {
        t.send(net, "t1");
        t.send(net, "t1");
        lightsmith_page_lab::kit::Tool::event(t, &json!({ "type": "rent-text", "id": "t1", "text": "Hel" }), net);
        assert_eq!(t.talks["t1"].writing, "Hel");
    });
    assert_eq!(h.brain.calls("POST", "/api/lab/rent/chat").len(), 1);
    assert_eq!(h.brain.calls("POST", "/api/lab/rent/chat")[0].body, json!({ "id": "t1", "messages": [{ "role": "user", "content": "Hi" }], "think": false }));
    assert_eq!(h.tool.talks["t1"].messages[1]["content"], "Hello.");
    h.brain.on("POST", "/api/lab/rent/mark", json!({ "saved": "test", "count": 1 }));
    h.with(|t, net| t.mark(net, "t1", 1, "test"));
    assert_eq!(h.brain.calls("POST", "/api/lab/rent/mark")[0].body["messages"].as_array().unwrap().len(), 2);
    assert_eq!(h.tool.talks["t1"].marked[&1], "test");
    h.frame();
    h.tool.talks.get_mut("t1").unwrap().input = "More".into();
    h.brain.fail("POST", "/api/lab/rent/chat", 400, "That chat isn't ready, or it has ended.");
    h.with(|t, net| t.send(net, "t1"));
    let t = &h.tool.talks["t1"];
    assert_eq!((t.input.as_str(), t.messages.len(), t.busy), ("More", 2, false), "the question comes back to the box");
    h.frame();
}
