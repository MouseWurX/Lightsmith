//! Interpretability tools against the fake brain: MoE router tracing (peek) and the activation monitor (watch).
mod support;
use lightsmith_page_lab::tools::peek::Peek;
use lightsmith_page_lab::tools::watch::viewer::Zoom;
use lightsmith_page_lab::tools::watch::Watch;
use serde_json::{json, Value};
use support::*;

// ---- MoE router tracing ----

fn peek_view() -> Value {
    json!({
        "brain": "qwen-35b", "have": true, "experts": 4, "layers": 2, "when": "2026-11-30",
        "live": { "ok": true, "why": "" },
        "things": [ { "name": "Coding", "source": "imatrix", "tokens": 100, "counts": [[3, 0, 1, 0], [0, 2, 2, 0]] }, { "name": "Chat", "source": "peek", "tokens": 20, "counts": [[1, 1, 0, 0], [0, 0, 1, 1]] } ],
        "total": [[4, 1, 1, 0], [0, 2, 3, 1]],
        "perLayer": [ { "layer": 0, "used": 3, "cold": 1, "coldIds": [3] }, { "layer": 1, "used": 3, "cold": 1, "coldIds": [0] } ],
        "cold": 2, "coldShare": 25, "keepFile": "qwen-keep.json", "file": "peek",
        "switch": { "can": true, "state": null }
    })
}

fn ask_answer(q: &str) -> Value {
    json!({ "answer": format!("Answer to {}", q), "words": [ { "text": "Hi", "layers": [[0, 1], [2]] }, { "text": " there", "layers": [[1], [3]] } ],
            "lit": [[0, 1], [2, 3]], "counts": [[1, 2, 0, 0], [0, 0, 1, 1]], "used": 4, "share": 50, "tps": 31.5, "masked": false,
            "perWord": null, "ownPerWord": 8, "perWordGuess": "", "tallied": null })
}

fn peek_with_brain() -> ToolHarness<Peek> {
    let mut h = ToolHarness::new(Peek::default());
    h.brain.on("POST", "/api/lab/peek", peek_view());
    h.load();
    h.with(|t, n| t.pick_brain(n, "qwen-35b"));
    h
}

#[test]
fn peek_reads_nothing_until_a_model_is_picked_then_reads_its_map() {
    let mut h = ToolHarness::new(Peek::default());
    h.brain.on("POST", "/api/lab/peek", peek_view());
    h.load(); h.frame();
    assert!(h.brain.log().is_empty(), "no model, no call");
    h.with(|t, n| t.pick_brain(n, "qwen-35b"));
    let calls = h.brain.calls("POST", "/api/lab/peek");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].body, json!({ "brain": "qwen-35b" }));
    assert!(h.tool.data["have"].as_bool().unwrap());
    assert_eq!(h.tool.shown().unwrap().len(), 2);
    h.tool.thing = "1".into();
    assert_eq!(h.tool.shown().unwrap()[0], Some(vec![1.0, 1.0, 0.0, 0.0]));
    h.tool.show_cold = true;
    h.frame();
    // Refresh reads the same model again.
    h.load();
    assert_eq!(h.brain.calls("POST", "/api/lab/peek").len(), 2);
}

#[test]
fn peek_ask_sends_the_question_and_shows_the_trace() {
    let mut h = peek_with_brain();
    h.brain.on("POST", "/api/lab/peek/ask", ask_answer("q1"));
    h.tool.question = "What is a prime?".into();
    h.tool.tally = true;
    h.with(|t, n| t.ask(n, false, false));
    let c = h.brain.calls("POST", "/api/lab/peek/ask");
    assert_eq!(c[0].body, json!({ "brain": "qwen-35b", "question": "What is a prime?", "tally": true, "unload": false }));
    assert_eq!(h.tool.asks.len(), 1);
    assert_eq!(h.tool.thing, "live");
    assert_eq!(h.tool.asks[0]["question"], "What is a prime?");
    assert_eq!(h.brain.calls("POST", "/api/lab/peek").len(), 2, "a tallied answer re-reads the map");
    h.frame();
    // Token by token
    h.tool.scrub = 1;
    assert_eq!(h.tool.shown().unwrap(), vec![Some(vec![0.0, 1.0, 0.0, 0.0]), Some(vec![0.0, 0.0, 0.0, 1.0])]);
    h.frame();
    // Keep only these, with experts per token set
    h.tool.per_word = " 4 ".into();
    h.with(|t, n| t.ask(n, true, false));
    let c = h.brain.calls("POST", "/api/lab/peek/ask");
    assert_eq!(c[1].body["perWord"], "4");
    assert_eq!(c[1].body["maskCounts"], json!([[1, 2, 0, 0], [0, 0, 1, 1]]));
    assert_eq!(h.tool.asks.len(), 2);
    h.tool.compare = true; h.tool.scrub = -1;
    h.frame();
    h.tool.clear();
    assert!(h.tool.asks.is_empty() && h.tool.thing == "total");
}

#[test]
fn peek_ask_asks_before_unloading_the_chat_model() {
    let mut h = peek_with_brain();
    h.brain.on("POST", "/api/lab/peek/ask", json!({ "needUnload": true, "names": ["Qwen3.6 35B"] }));
    h.with(|t, n| t.ask(n, false, false));
    assert_eq!(h.tool.ask_unload.as_ref().unwrap().names, vec!["Qwen3.6 35B".to_string()]);
    assert!(h.tool.asks.is_empty());
    h.frame();
    h.brain.on("POST", "/api/lab/peek/ask", ask_answer("q"));
    h.with(|t, n| t.ask(n, false, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/peek/ask")[1].body["unload"], true);
    assert!(h.tool.ask_unload.is_none());
}

#[test]
fn peek_errors_are_shown_and_the_map_is_read_again() {
    let mut h = peek_with_brain();
    h.brain.fail("POST", "/api/lab/peek/ask", 403, "Lab jobs can only be started on this computer.");
    h.with(|t, n| t.ask(n, false, false));
    assert_eq!(h.tool.msg, "Lab jobs can only be started on this computer.");
    assert_eq!(h.brain.calls("POST", "/api/lab/peek").len(), 2);
    h.frame();
    h.brain.on("POST", "/api/lab/peek/ask", json!({ "ok": false, "why": "Type a question to ask." }));
    h.with(|t, n| t.ask(n, false, false));
    assert_eq!(h.tool.msg, "Type a question to ask.");
    h.frame();
}

#[test]
fn peek_cut_makes_a_keep_file_for_the_builder_and_the_forge_link_opens_forge() {
    let mut h = peek_with_brain();
    h.brain.on("POST", "/api/lab/peek/keep", json!({ "file": "/lab/usage/qwen-keep.json", "experts": 96 }));
    h.with(|t, n| t.cut_out(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/peek/keep")[0].body, json!({ "brain": "qwen-35b" }));
    assert_eq!(h.tool.cut, Some(json!({ "brain": "qwen-35b", "file": "/lab/usage/qwen-keep.json", "experts": 96 })));
    // From the last question: its counts go along.
    h.brain.on("POST", "/api/lab/peek/ask", ask_answer("q"));
    h.with(|t, n| t.ask(n, false, false));
    h.with(|t, n| t.cut_out(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/peek/keep")[1].body["counts"], json!([[1, 2, 0, 0], [0, 0, 1, 1]]));
    let open = h.with(|t, n| { t.to_forge(n); n.open });
    assert_eq!(open, Some("forge"));
    h.brain.fail("POST", "/api/lab/peek/keep", 200, "There's no tally for this brain yet.");
    h.tool.thing = "total".into();
    h.with(|t, n| t.cut_out(n));
    assert!(h.tool.msg.contains("no tally"));
    h.frame();
}

#[test]
fn peek_switch_and_back_on() {
    let mut h = peek_with_brain();
    h.brain.on("POST", "/api/lab/peek/switch", json!({ "needUnload": true, "names": ["Bob"] }));
    h.with(|t, n| t.switch_experts(n, false, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/peek/switch")[0].body, json!({ "brain": "qwen-35b", "back": false, "unload": false }));
    assert!(h.tool.switch_ask.is_some());
    h.frame();
    h.brain.on("POST", "/api/lab/peek/switch", json!({ "switch": { "can": true, "state": { "off": 12 } } }));
    h.with(|t, n| t.switch_experts(n, false, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/peek/switch")[1].body["unload"], true);
    assert_eq!(h.tool.data["switch"]["state"]["off"], 12);
    h.frame();
    h.with(|t, n| t.switch_experts(n, true, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/peek/switch")[2].body["back"], true);
}

#[test]
fn peek_saves_experts_per_token_for_chats() {
    let mut h = peek_with_brain();
    let mut a = ask_answer("q"); a["perWord"] = json!(4); a["perWordGuess"] = json!("about 1.3 times as fast");
    h.brain.on("POST", "/api/lab/peek/ask", a);
    h.tool.per_word = "4".into();
    h.with(|t, n| t.ask(n, false, false));
    h.frame();
    h.with(|t, n| t.use_per_word(n));
    assert_eq!(h.brain.calls("POST", "/api/settings")[0].body, json!({ "speed": { "expertsPerWord": { "qwen-35b": 4 } } }));
    assert!(h.tool.per_word_saved.starts_with("Saved"));
}

#[test]
fn peek_draws_when_tracing_is_not_available() {
    let mut h = ToolHarness::new(Peek::default());
    h.brain.on("POST", "/api/lab/peek", json!({ "brain": "qwen-35b", "have": false, "experts": 128, "layers": 40, "live": { "ok": false, "why": "The engine cannot report experts." } }));
    h.with(|t, n| t.pick_brain(n, "qwen-35b"));
    assert!(h.tool.shown().is_none());
    h.frame();
    h.lab = json!({ "brains": [] });
    h.frame();
}

// ---- activation monitor ----

fn watch_list() -> Value {
    json!({
        "brains": [ { "id": "qwen-35b", "name": "Qwen3.6 35B-A3B", "experts": 4, "layers": 2, "engineLayers": 2 } ],
        "skills": [ { "id": "code", "label": "Coding", "count": 6, "questions": ["Sort a list", "Reverse a string"], "extra": false },
                    { "id": "chat", "label": "Chat", "count": 6, "questions": ["Say hello"], "extra": false },
                    { "id": "maths", "label": "Maths", "count": 6, "questions": ["2+2?"], "extra": true } ],
        "maxSkills": 16, "perChoices": [2, 4, 6], "per": 4, "ownMax": 6, "words": 48, "wordsThink": 160
    })
}

fn brain_view() -> Value {
    let mut v = watch_list();
    v["brain"] = json!("qwen-35b"); v["experts"] = json!(4); v["layers"] = json!(2); v["live"] = json!({ "ok": true, "why": "" });
    v["recordings"] = json!([ { "id": "rec-1", "name": "Qwen, 2 skills", "when": "2026-11-30", "at": 1, "skills": ["Coding", "Chat"], "clips": 2, "words": 6, "saw": "6 of 8 experts were picked." },
                              { "id": "rec-0", "name": "Qwen, older", "when": "2026-11-29", "at": 0, "skills": ["Coding"], "clips": 1, "words": 4, "saw": "" } ]);
    v
}

fn recording() -> Value {
    json!({
        "format": "bob-expert-recording", "version": 1, "id": "rec-1", "name": "Qwen, 2 skills", "when": "2026-11-30",
        "brain": { "name": "Qwen3.6 35B-A3B", "experts": 4, "layers": 2, "used": 1, "kind": "experts" },
        "skills": [ { "id": "code", "label": "Coding" }, { "id": "chat", "label": "Chat" } ],
        "clips": [
            { "skill": "code", "question": "Sort a list", "answer": "Use sort.", "prompt": 2, "words": ["Sort", " list", " Use", " sort"], "e": [[[0],[0]], [[0],[1]], [[0],[0]], [[1],[0]]], "last": "." },
            { "skill": "chat", "question": "Say hello", "answer": "Hi.", "prompt": 1, "words": ["Hello", " <think>"], "e": [[[2],[2]], [[2],[3]]], "last": "!" }
        ],
        "parts": { "layers": [ { "experts": 10, "other": 2 }, { "experts": 10, "other": 2 } ], "outside": 4, "kinds": { "attention": 3, "router": 0.1, "norms": 0.1, "tables": 4, "rest": 0 } },
        "saw": "", "from": "rec-0", "keep": null
    })
}

fn watch_loaded() -> ToolHarness<Watch> {
    let mut h = ToolHarness::new(Watch::default());
    h.brain.on("GET", "/api/lab/watch", watch_list());
    h.brain.on("POST", "/api/lab/watch/view", brain_view());
    h.load();
    h
}

#[test]
fn watch_load_lists_models_and_reads_the_only_one() {
    let mut h = watch_loaded();
    assert_eq!(h.brain.calls("GET", "/api/lab/watch").len(), 1);
    assert_eq!(h.tool.brain, "qwen-35b", "the only model is picked");
    assert_eq!(h.brain.calls("POST", "/api/lab/watch/view")[0].body, json!({ "brain": "qwen-35b" }));
    assert_eq!(h.tool.per, 4);
    let p = h.tool.picked.clone().unwrap();
    assert!(p.contains("code") && p.contains("chat") && !p.contains("maths"), "extra skills start unticked");
    assert_eq!(h.tool.count(), 8);
    h.tool.show_qs = true; h.tool.confirm_del = "rec-1".into();
    h.frame();
}

#[test]
fn watch_start_sends_the_scan_and_asks_before_unloading() {
    let mut h = watch_loaded();
    h.brain.on("POST", "/api/lab/watch/start", json!({ "needUnload": true, "names": ["Qwen3.5 4B"] }));
    h.tool.toggle_skill("chat", false);
    h.tool.own_name = "Cooking".into(); h.tool.own_qs = "Boil an egg\n\nBake bread".into();
    h.tool.think = true; h.tool.what = "heads".into();
    assert_eq!(h.tool.count(), 4 + 2);
    h.with(|t, n| t.start(n, false));
    let c = h.brain.calls("POST", "/api/lab/watch/start");
    assert_eq!(c[0].body, json!({ "brain": "qwen-35b", "skills": ["code"], "per": 4, "think": true, "what": "heads", "own": { "name": "Cooking", "questions": "Boil an egg\n\nBake bread" }, "unload": false }));
    assert_eq!(h.tool.ask_unload, Some(vec!["Qwen3.5 4B".to_string()]));
    h.frame();
    h.brain.on("POST", "/api/lab/watch/start", json!({ "started": { "id": "r2", "kind": "watch", "state": "running" } }));
    h.with(|t, n| t.start(n, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/watch/start")[1].body["unload"], true);
    assert!(h.tool.ask_unload.is_none());
    assert!(h.tool.note.starts_with("The scan has started"));
    h.brain.on("POST", "/api/lab/watch/start", json!({ "ok": false, "why": "Tick at least one skill to ask about." }));
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.msg, "Tick at least one skill to ask about.");
    h.frame();
}

#[test]
fn watch_queue_and_delete() {
    let mut h = watch_loaded();
    h.with(|t, n| t.queue(n));
    let q = &h.brain.calls("POST", "/api/lab/queue")[0].body;
    assert_eq!(q["add"]["kind"], "watch");
    assert_eq!(q["add"]["label"], "fNRI scan of Qwen3.6 35B-A3B");
    assert_eq!(q["add"]["body"]["brain"], "qwen-35b");
    assert_eq!(q["add"]["body"]["per"], 4);
    h.brain.clear();
    h.with(|t, n| t.delete(n, "rec-0"));
    assert_eq!(h.brain.calls("POST", "/api/lab/watch/delete")[0].body, json!({ "brain": "qwen-35b", "id": "rec-0" }));
    assert_eq!(h.brain.calls("POST", "/api/lab/watch/view").len(), 1, "the list is read again");
    h.brain.fail("POST", "/api/lab/watch/delete", 403, "Lab jobs can only be started on this computer.");
    h.with(|t, n| t.delete(n, "rec-0"));
    assert!(h.tool.msg.contains("only be started"));
}

#[test]
fn watch_reads_the_list_again_when_a_lab_job_ends() {
    let mut h = watch_loaded();
    h.brain.clear();
    h.event(json!({ "type": "lab", "run": { "kind": "watch", "state": "running" } }));
    assert!(h.brain.calls("POST", "/api/lab/watch/view").is_empty(), "progress alone reads nothing");
    h.event(json!({ "type": "lab-done", "name": "fNRI: Qwen", "ok": true }));
    assert_eq!(h.brain.calls("POST", "/api/lab/watch/view").len(), 1);
}

#[test]
fn watch_load_error_and_not_available() {
    let mut h = ToolHarness::new(Watch::default());
    h.brain.fail("GET", "/api/lab/watch", 500, "Something broke.");
    h.load(); h.frame();
    assert_eq!(h.tool.msg, "Something broke.");
    let mut v = brain_view(); v["live"] = json!({ "ok": false, "why": "No engine." });
    h.brain.on("GET", "/api/lab/watch", watch_list());
    h.brain.on("POST", "/api/lab/watch/view", v);
    h.load(); h.frame();
    assert_eq!(h.tool.bv["live"]["why"], "No engine.");
}

fn watch_viewing() -> ToolHarness<Watch> {
    let mut h = watch_loaded();
    h.brain.on("POST", "/api/lab/watch/read", recording());
    h.with(|t, n| t.open_scan(n, "rec-1"));
    h
}

#[test]
fn watch_opens_a_scan_in_the_viewer_and_plays_it() {
    let mut h = watch_viewing();
    assert_eq!(h.brain.calls("POST", "/api/lab/watch/read")[0].body, json!({ "brain": "qwen-35b", "id": "rec-1" }));
    // made from rec-0: Before and after opens it right away
    assert_eq!(h.brain.calls("POST", "/api/lab/watch/read").len(), 2);
    let v = h.tool.viewer.as_ref().unwrap();
    assert_eq!(v.frames.len(), 6);
    assert_eq!(v.cmp_with, "rec-0");
    assert!(v.cmp.is_some(), "the same recording compares with itself");
    h.frame();
    let v = h.tool.viewer.as_mut().unwrap();
    v.step(1); v.step(1); v.step(1); v.step(1);
    assert_eq!(v.t, 4.0);
    v.jump_clip(-1); assert_eq!(v.t, 0.0);
    v.jump_clip(1); assert_eq!(v.t, 4.0);
    v.play(true); assert!(v.playing);
    h.frame();
    let v = h.tool.viewer.as_mut().unwrap();
    v.set_only("chat"); assert_eq!(v.frames.len(), 2);
    v.zoom = Zoom::Floor; v.hidden.insert(lightsmith_page_lab::tools::watch::viewer::Hide::Never);
    h.frame();
    let v = h.tool.viewer.as_mut().unwrap();
    v.zoom = Zoom::Expert; v.floor = 1; v.expert = 3;
    h.frame();
    h.with(|t, n| t.viewer.as_mut().unwrap().set_by(n, "p6"));
    assert!(!h.tool.viewer.as_ref().unwrap().rec.patterns.is_empty());
    h.frame();
}

#[test]
fn watch_viewer_rescans_with_a_cut_and_with_dials() {
    let mut h = watch_viewing();
    h.brain.on("POST", "/api/lab/watch/start", json!({ "needUnload": true, "names": ["Bob"] }));
    {
        let v = h.tool.viewer.as_mut().unwrap();
        v.cut_on = true; v.keep_n = 2; v.recut();
        assert!(v.off.is_some());
    }
    h.frame();
    h.with(|t, n| t.viewer.as_mut().unwrap().rescan_cut(n));
    let c = h.brain.calls("POST", "/api/lab/watch/start");
    assert_eq!(c[0].body["again"], "rec-1");
    assert_eq!(c[0].body["unload"], false);
    assert_eq!(c[0].body["keep"].as_array().unwrap().len(), 2);
    assert_eq!(c[0].body["keep"][0].as_array().unwrap().len(), 2);
    assert!(h.tool.viewer.as_ref().unwrap().asked_unload);
    h.brain.on("POST", "/api/lab/watch/start", json!({ "started": {} }));
    h.with(|t, n| t.viewer.as_mut().unwrap().rescan_cut(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/watch/start")[1].body["unload"], true);
    {
        let v = h.tool.viewer.as_mut().unwrap();
        v.dial_what = "part".into(); v.floor = 1; v.expert = 1; v.dial_scale = 1.5; v.set_dial();
        v.dial_what = "attn".into(); v.floor = 0; v.dial_scale = 0.5; v.set_dial();
        v.dial_what = "skill".into(); v.dial_skill = 1; v.dial_scale = 0.0; v.set_dial();
        assert_eq!(v.dials.len(), 3);
    }
    h.frame();
    h.with(|t, n| t.viewer.as_mut().unwrap().rescan_dials(n));
    let b = &h.brain.calls("POST", "/api/lab/watch/start")[2].body;
    assert_eq!(b["again"], "rec-1"); assert_eq!(b["what"], ""); assert_eq!(b["unload"], false);
    let dials = b["dials"].as_array().unwrap();
    assert!(dials.contains(&json!({ "kind": "expert", "layer": 1, "index": 1, "scale": 1.5 })));
    assert!(dials.contains(&json!({ "kind": "attn", "layer": 0, "index": 0, "scale": 0.5 })));
    assert!(dials.contains(&json!({ "kind": "expert", "layer": 1, "index": 2, "scale": 0.0 })), "Chat's experts turned off");
    h.brain.fail("POST", "/api/lab/watch/start", 403, "Lab jobs can only be started on this computer.");
    h.with(|t, n| t.viewer.as_mut().unwrap().rescan_dials(n));
    assert!(h.tool.viewer.as_ref().unwrap().says.contains("only be started"));
    h.frame();
}

#[test]
fn watch_viewer_saves_training_targets() {
    let mut h = watch_viewing();
    h.brain.on("POST", "/api/lab/watch/targets", json!({ "id": "t1", "count": 3, "label": "Coding experts" }));
    let ch = h.tool.viewer.as_ref().unwrap().train_choices();
    assert_eq!(ch[0].0, "skill:0");
    {
        let v = h.tool.viewer.as_mut().unwrap();
        v.train_from = "skill:0".into(); v.train_name = "Coding experts".into();
    }
    h.with(|t, n| t.viewer.as_mut().unwrap().save_targets(n));
    let b = &h.brain.calls("POST", "/api/lab/watch/targets")[0].body;
    assert_eq!(b["brain"], "qwen-35b"); assert_eq!(b["from"], "rec-1"); assert_eq!(b["why"], "skill"); assert_eq!(b["skill"], "code");
    assert_eq!(b["label"], "Coding experts"); assert_eq!(b["kind"], "experts");
    assert!(b["targets"].as_array().unwrap().iter().all(|t| t["kind"] == "expert" && t.get("scale").is_none()));
    assert!(h.tool.viewer.as_ref().unwrap().train_says.starts_with("Saved \"Coding experts\" (3 parts)"));
    h.brain.on("POST", "/api/lab/watch/targets", json!({ "ok": false, "why": "No such scan." }));
    h.with(|t, n| t.viewer.as_mut().unwrap().save_targets(n));
    assert!(h.tool.viewer.as_ref().unwrap().train_says.contains("No such scan."));
}

#[test]
fn watch_viewer_weight_and_difference_maps() {
    let mut h = watch_viewing();
    h.brain.on("POST", "/api/lab/watch/weights", json!({ "kind": "weights", "vals": [[0.1, 0.5, null, 1.0], [0.0, 0.2, 0.3, 0.4]], "raw": [[1, 2, null, 3], [1, 1, 1, 1]], "vs": "", "ms": 3 }));
    h.with(|t, n| t.viewer.as_mut().unwrap().set_by(n, "w"));
    assert_eq!(h.brain.calls("POST", "/api/lab/watch/weights")[0].body, json!({ "brain": "qwen-35b", "vs": "", "kind": "experts", "experts": 4, "layers": 2 }));
    assert!(h.tool.viewer.as_ref().unwrap().heat.is_some());
    h.frame();
    h.with(|t, n| t.viewer.as_mut().unwrap().set_by(n, "d"));
    assert_eq!(h.brain.calls("POST", "/api/lab/watch/weights").len(), 1, "no call until a model is picked");
    h.brain.on("POST", "/api/lab/watch/weights", json!({ "kind": "change", "vals": [[0.1, 0.5, 0.2, 1.0], [0.0, 0.2, 0.3, 0.4]], "raw": [[0.1, 0.2, 0.2, 0.3], [0.5, 0.5, 0.5, 0.5]], "vs": "Qwen3.5 4B", "ms": 3 }));
    h.with(|t, n| { let v = t.viewer.as_mut().unwrap(); v.vs = "qwen-4b".into(); v.load_weights(n); });
    assert_eq!(h.brain.calls("POST", "/api/lab/watch/weights")[1].body["vs"], "qwen-4b");
    assert!(h.tool.viewer.as_ref().unwrap().heat_says.contains("Layer 2 changed the most"));
    h.frame();
    h.brain.fail("POST", "/api/lab/watch/weights", 500, "Already reading these weights.");
    h.with(|t, n| t.viewer.as_mut().unwrap().load_weights(n));
    assert_eq!(h.tool.viewer.as_ref().unwrap().says, "Already reading these weights.");
    h.with(|t, n| t.viewer.as_mut().unwrap().set_by(n, ""));
    assert!(h.tool.viewer.as_ref().unwrap().heat.is_none());
    h.frame();
}

#[test]
fn watch_viewer_compares_with_another_models_scan() {
    let mut h = ToolHarness::new(Watch::default());
    let mut list = watch_list();
    list["brains"] = json!([ { "id": "qwen-35b", "name": "Qwen3.6 35B-A3B", "experts": 4, "layers": 2 }, { "id": "cut", "name": "Qwen cut", "experts": 2, "layers": 2 } ]);
    h.brain.on("GET", "/api/lab/watch", list);
    h.brain.on("POST", "/api/lab/watch/view", brain_view());
    h.load();
    h.with(|t, n| t.pick_brain(n, "qwen-35b"));
    let mut r = recording(); r["from"] = json!("");
    h.brain.on("POST", "/api/lab/watch/read", r);
    h.with(|t, n| t.open_scan(n, "rec-1"));
    // the other model with the same layer count is listed too
    let views = h.brain.calls("POST", "/api/lab/watch/view");
    assert_eq!(views.last().unwrap().body, json!({ "brain": "cut" }));
    let others = h.tool.viewer.as_ref().unwrap().cmp_others.clone();
    assert!(others.iter().any(|o| o.0 == "cut|rec-1"));
    // a smaller model without a keep file cannot be lined up
    let mut small = recording(); small["brain"]["experts"] = json!(2); small["brain"]["name"] = json!("Qwen cut");
    small["clips"][1]["e"] = json!([[[1],[1]], [[1],[0]]]);
    h.brain.on("POST", "/api/lab/watch/read", small.clone());
    h.with(|t, n| t.viewer.as_mut().unwrap().compare_with(n, "cut|rec-1"));
    assert_eq!(h.brain.calls("POST", "/api/lab/watch/read").last().unwrap().body, json!({ "brain": "cut", "id": "rec-1" }));
    let v = h.tool.viewer.as_ref().unwrap();
    assert!(v.cmp.is_none() && v.cmp_says.contains("keep file"));
    // with its keep file it lines up
    small["keep"] = json!({ "experts": 4, "layers": [[0, 2], [0, 3]] });
    h.brain.on("POST", "/api/lab/watch/read", small);
    h.with(|t, n| t.viewer.as_mut().unwrap().compare_with(n, "cut|rec-1"));
    let v = h.tool.viewer.as_ref().unwrap();
    assert!(v.cmp.as_ref().unwrap().cross);
    assert!(v.cmp_says.contains("gave the same answer"), "{}", v.cmp_says);
    h.frame();
    h.with(|t, n| t.viewer.as_mut().unwrap().compare_with(n, ""));
    assert!(h.tool.viewer.as_ref().unwrap().cmp.is_none());
}

#[test]
fn watch_viewer_reports_a_bad_recording() {
    let mut h = watch_loaded();
    h.brain.on("POST", "/api/lab/watch/read", json!({ "format": "something-else" }));
    h.with(|t, n| t.open_scan(n, "rec-1"));
    assert!(h.tool.viewer.is_none());
    assert!(h.tool.view_err.contains("not an expert recording"));
    h.brain.fail("POST", "/api/lab/watch/read", 200, "That recording isn't here any more.");
    h.with(|t, n| t.open_scan(n, "rec-9"));
    assert!(h.tool.view_err.contains("isn't here any more"));
    h.frame();
}
