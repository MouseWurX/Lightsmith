//! The quantization ladder, context length and speculative decoding tools against the fake brain: the routes they
//! read, the exact bodies their buttons send, and how good, refused and failed answers land and draw.
mod support;
use lightsmith_page_lab::tools::context::{math, Context};
use lightsmith_page_lab::tools::ladder::{self, Ladder, Unload};
use lightsmith_page_lab::kit::Tool;
use lightsmith_page_lab::tools::turbo::Turbo;
use serde_json::{json, Value};
use support::*;

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

fn ladder_lab() -> Value {
    let mut v = lab_view();
    v["playMaxGB"] = json!(9);
    v["ladderSteps"] = json!([{ "type": "Q8_0", "label": "Q8" }, { "type": "Q6_K", "label": "Q6" }, { "type": "Q4_K_M", "label": "Q4" }]);
    v["brains"].as_array_mut().unwrap().push(json!({ "id": "gemma-1b-f16", "name": "Gemma 1B F16", "facts": { "fullSize": true, "sizeGB": 2.0, "fileType": "F16" } }));
    v["ladders"] = json!([{
        "id": "gemma-1b", "brain": { "name": "Gemma 1B F16" }, "when": "2026-11-30", "state": "done", "deleted": false, "diskGB": 3.1,
        "rows": [ { "type": "Q8_0", "label": "Q8", "sizeGB": 1.1, "score": 71, "tps": 88.5, "ppl": 10.2, "rel": 1.0, "verdict": "same quality" },
                  { "type": "Q4_K_M", "label": "Q4", "sizeGB": 0.6, "score": 66, "tps": 120, "ppl": 11.5, "rel": 1.13, "verdict": "noticeably worse" } ],
        "saw": "Q8 is the smallest size here that's still close to Q8.", "notes": ["Perplexity skipped."],
        "asked": { "question": "Why is the sky blue?", "when": "2026-11-30", "answers": [ { "label": "Q8", "text": "Rayleigh scattering.", "seconds": 2.1 }, { "label": "Q4", "text": "", "seconds": 1.4 } ] }
    }]);
    v
}

fn bodies(h: &FakeBrain, path: &str) -> Vec<Value> { h.calls("POST", path).into_iter().map(|r| r.body).collect() }

// ---- quantization ladder ----

#[test]
fn ladder_starts_only_from_small_full_size_models() {
    let lab = ladder_lab();
    let ids: Vec<&str> = ladder::starts(&lab).iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vec!["gemma-1b-f16"]);
    assert!(ladder::why_not(&lab["brains"][0], 9.0).contains("already quantized"));
    let big = json!({ "facts": { "fullSize": true, "sizeGB": 16.0 } });
    assert!(ladder::why_not(&big, 9.0).contains("16 GB"));
    let t = ladder::ladder_table(&lab["ladders"][0]);
    assert_eq!(t.rows[1], vec!["Q4", "0.6 GB", "66", "120", "11.5", "1.13x", "noticeably worse"]);
}

#[test]
fn ladder_plans_starts_and_answers_the_gpu_offer() {
    let mut h = ToolHarness::new(Ladder::default());
    h.lab = ladder_lab();
    h.brain.on("POST", "/api/lab/ladder/plan", json!({ "problems": [], "notes": ["Perplexity is skipped."], "diskGB": 3.1, "steps": ["Q8", "Q6", "Q4"] }));
    h.load();
    assert!(h.brain.log().is_empty(), "the ladder reads only the Lab view");
    h.frame();
    h.with(|t, n| t.select(n, "gemma-1b-f16"));
    assert_eq!(bodies(&h.brain, "/api/lab/ladder/plan"), vec![json!({ "from": "gemma-1b-f16", "types": [] })]);
    assert_eq!(h.tool.plan["diskGB"], 3.1);
    h.frame();

    // Unticking Q6 sends the other two; ticking it back means "all" again.
    let lab = h.lab.clone();
    h.with(|t, n| t.toggle_type(n, &lab, "Q6_K", false));
    assert_eq!(bodies(&h.brain, "/api/lab/ladder/plan")[1], json!({ "from": "gemma-1b-f16", "types": ["Q8_0", "Q4_K_M"] }));
    h.with(|t, n| t.toggle_type(n, &lab, "Q6_K", true));
    assert!(h.tool.types.is_empty());

    h.brain.on("POST", "/api/lab/ladder", json!({ "needUnload": true, "names": ["Qwen3.6 35B"] }));
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.unload, Some(Unload::Ladder(vec!["Qwen3.6 35B".into()])));
    h.frame();
    h.brain.on("POST", "/api/lab/ladder", json!({ "started": { "id": "lab-1", "kind": "ladder", "state": "running" } }));
    h.with(|t, n| t.answer_unload(n, true));
    assert_eq!(bodies(&h.brain, "/api/lab/ladder"), vec![json!({ "from": "gemma-1b-f16", "types": [], "unload": false }), json!({ "from": "gemma-1b-f16", "types": [], "unload": true })]);
    assert_eq!(h.tool.unload, None);
    assert!(h.tool.from.is_empty() && h.tool.plan.is_null(), "a started ladder clears the form");
    h.frame();
}

#[test]
fn ladder_queues_asks_deletes_saves_and_stops() {
    let mut h = ToolHarness::new(Ladder::default());
    h.lab = ladder_lab();
    let lab = h.lab.clone();
    h.tool.from = "gemma-1b-f16".into();
    h.brain.on("POST", "/api/lab/queue", json!({ "queue": { "paused": false, "items": [] } }));
    h.with(|t, n| t.queue(n, &lab));
    assert_eq!(bodies(&h.brain, "/api/lab/queue"), vec![json!({ "add": { "kind": "ladder", "body": { "from": "gemma-1b-f16", "types": [] }, "label": "Quantization ladder for Gemma 1B F16" } })]);
    assert!(h.tool.from.is_empty());

    h.tool.toggle_ask("gemma-1b");
    assert_eq!(h.tool.open, "gemma-1b");
    h.frame();
    h.tool.question = "Why is the sky blue?".into();
    h.brain.on("POST", "/api/lab/ladder/ask", json!({ "needUnload": true, "names": ["Chat model"] }));
    h.with(|t, n| t.ask(n, "gemma-1b", false));
    assert_eq!(h.tool.unload, Some(Unload::Ask("gemma-1b".into(), vec!["Chat model".into()])));
    h.frame();
    h.brain.on("POST", "/api/lab/ladder/ask", json!({ "started": {} }));
    h.with(|t, n| t.answer_unload(n, true));
    assert_eq!(bodies(&h.brain, "/api/lab/ladder/ask")[1], json!({ "id": "gemma-1b", "question": "Why is the sky blue?", "unload": true }));
    assert_eq!(h.tool.unload, None);

    h.tool.toggle_delete("gemma-1b");
    h.frame();
    h.brain.on("POST", "/api/lab/ladder/delete", json!({ "freedGB": 3.0 }));
    h.with(|t, n| t.delete(n, "gemma-1b"));
    assert_eq!(bodies(&h.brain, "/api/lab/ladder/delete"), vec![json!({ "id": "gemma-1b" })]);
    assert!(h.tool.confirm_del.is_empty() && h.tool.open.is_empty());
    assert!(h.tool.note.contains("3 GB"));

    h.brain.on("POST", "/api/lab/save", json!({ "file": "quantization-ladder.md" }));
    h.tool.saves.entry("ladder-gemma-1b".into()).or_default().format = "csv".into();
    h.with(|t, n| t.save(n, &lab, "gemma-1b"));
    let b = &bodies(&h.brain, "/api/lab/save")[0];
    assert_eq!(b["format"], "csv");
    assert_eq!(b["hardware"], false);
    assert_eq!(b["title"], "Quantization ladder: Gemma 1B F16");
    assert_eq!(b["rows"][0][0], "Q8");
    assert_eq!(h.tool.saves["ladder-gemma-1b"].saved, "quantization-ladder.md");

    h.with(|t, n| t.stop(n));
    assert_eq!(bodies(&h.brain, "/api/lab/stop"), vec![json!({})]);
    h.frame();
}

#[test]
fn only_the_latest_plan_answer_is_kept() {
    let mut h = ToolHarness::new(Ladder::default());
    h.lab = ladder_lab();
    h.brain.on("POST", "/api/lab/ladder/plan", json!({ "problems": [], "notes": [], "diskGB": 3.1 }));
    // Two quick picks: both requests go out, only the second's answer may stay.
    h.with(|t, n| { t.select(n, "gemma-1b-f16"); t.select(n, "gemma-1b-f16"); });
    assert_eq!(h.brain.calls("POST", "/api/lab/ladder/plan").len(), 2);
    assert_eq!(h.tool.plan["diskGB"], 3.1);
    // A late answer to an older request is ignored.
    h.tool.plan = Value::Null;
    h.with(|t, n| t.reply("plan:1", Ok(json!({ "problems": ["stale"], "notes": [] })), n));
    assert!(h.tool.plan.is_null());
}

#[test]
fn ladder_shows_refusals_and_http_errors() {
    let mut h = ToolHarness::new(Ladder::default());
    h.lab = ladder_lab();
    h.brain.fail("POST", "/api/lab/ladder/plan", 400, "Pick a brain for the ladder.");
    h.with(|t, n| t.select(n, "nope"));
    assert_eq!(h.tool.msg, "Pick a brain for the ladder.");
    h.brain.on("POST", "/api/lab/ladder", json!({ "ok": false, "why": "The Lab is already busy with a job." }));
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.msg, "The Lab is already busy with a job.");
    h.brain.fail("POST", "/api/lab/save", 400, "There's nothing to save yet.");
    let lab = h.lab.clone();
    h.with(|t, n| t.save(n, &lab, "gemma-1b"));
    assert_eq!(h.tool.saves["ladder-gemma-1b"].error, "There's nothing to save yet.");
    h.frame();
    // A busy Lab and a ladder with no rows still draw.
    h.lab["runs"][0]["state"] = json!("running");
    h.lab["ladders"][0]["rows"] = json!([]);
    h.lab["ladders"][0]["deleted"] = json!(true);
    h.frame();
    // And with no model that can start it.
    h.lab = lab_view();
    h.frame();
}

// ---- context length ----

fn context_view() -> Value {
    json!({
        "brains": [ { "id": "qwen-4b", "name": "Qwen3.5 4B", "max": 32768, "perToken": 147456, "fileBytes": 2.5 * GIB, "sizeGB": 2.5 },
                    { "id": "odd", "name": "Odd model", "max": null, "perToken": 0, "fileBytes": 1.0 * GIB, "sizeGB": 1.0 } ],
        "cardBytes": 16.0 * GIB, "ramBytes": 32.0 * GIB, "forgetWindow": 2048,
        "runs": [ { "at": 1, "when": "2026-11-30", "brain": { "id": "qwen-4b", "name": "Qwen3.5 4B", "max": 32768 }, "stretch": 2, "squeeze": "half",
                    "rows": [ { "n": 1024, "label": "1K", "tokens": 1100, "firstWordS": 0.2, "readTps": 5000, "writeTps": 80.5, "found": true, "answer": "lantern", "past": false },
                              { "n": 65536, "label": "64K", "tokens": 66000, "firstWordS": 9.5, "readTps": 3000, "writeTps": 40.1, "found": false, "answer": "copper?", "past": true } ],
                    "forget": { "window": 2048, "turns": 20, "keptFrom": 9, "totalTokens": 4100, "whole": { "text": "Pickle", "right": true }, "windowed": { "text": "I don't know", "right": false } },
                    "saw": "It missed the note at 64K." } ]
    })
}

#[test]
fn context_loads_plans_starts_and_applies() {
    let mut h = ToolHarness::new(Context::default());
    h.brain.on("GET", "/api/lab/context", context_view());
    h.brain.on("POST", "/api/lab/context/plan", json!({ "problems": [], "notes": ["About 1 minute."], "sizes": [1024, 4096] }));
    h.load();
    assert_eq!(h.brain.calls("GET", "/api/lab/context").len(), 1);
    h.frame();
    h.with(|t, n| t.select(n, "qwen-4b"));
    assert_eq!(bodies(&h.brain, "/api/lab/context/plan")[0], json!({ "brain": "qwen-4b", "sizes": [1024, 4096, 16384, 32768], "stretch": 1, "squeeze": "half", "forget": true }));
    h.frame();
    h.with(|t, n| t.set_squeeze(n, "quarter"));
    h.with(|t, n| t.set_stretch(n, 2));
    h.with(|t, n| t.toggle_size(n, 65536, true));
    h.with(|t, n| t.toggle_size(n, 1024, false));
    h.with(|t, n| t.set_forget(n, false));
    assert_eq!(bodies(&h.brain, "/api/lab/context/plan").last().unwrap(), &json!({ "brain": "qwen-4b", "sizes": [4096, 16384, 32768, 65536], "stretch": 2, "squeeze": "quarter", "forget": false }));
    h.frame();

    h.brain.on("POST", "/api/lab/context/start", json!({ "needUnload": true, "names": ["Chat model"] }));
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.unload, Some(vec!["Chat model".to_string()]));
    assert_eq!(h.brain.calls("GET", "/api/lab/context").len(), 2, "a start reads the results again");
    h.frame();
    h.brain.on("POST", "/api/lab/context/start", json!({ "started": {} }));
    h.with(|t, n| t.start(n, true));
    assert_eq!(bodies(&h.brain, "/api/lab/context/start")[1], json!({ "brain": "qwen-4b", "sizes": [4096, 16384, 32768, 65536], "stretch": 2, "squeeze": "quarter", "forget": false, "unload": true }));
    assert_eq!(h.tool.unload, None);

    h.brain.on("POST", "/api/lab/context/use", json!({ "ctx": 32768, "label": "32K", "line": "Qwen3.5 4B now keeps 32K in mind." }));
    h.with(|t, n| t.apply(n, 32768));
    assert_eq!(bodies(&h.brain, "/api/lab/context/use"), vec![json!({ "brain": "qwen-4b", "ctx": 32768 })]);
    assert_eq!(h.tool.used, "Qwen3.5 4B now keeps 32K in mind.");

    h.brain.on("POST", "/api/lab/save", json!({ "file": "context.json" }));
    h.with(|t, n| t.save(n, 0));
    let b = &bodies(&h.brain, "/api/lab/save")[0];
    assert_eq!(b["title"], "Context length: Qwen3.5 4B");
    assert_eq!(b["rows"][1][0], "64K (YaRN)");
    assert_eq!(b["rows"][1][5], "No (\"copper?\")");
    h.frame();
    // A model whose shape is unknown draws a note instead of the meter.
    h.with(|t, n| t.select(n, "odd"));
    h.frame();
}

#[test]
fn context_reloads_when_its_job_ends_and_shows_errors() {
    let mut h = ToolHarness::new(Context::default());
    h.brain.fail("GET", "/api/lab/context", 500, "Context view broke");
    h.load();
    assert_eq!(h.tool.msg, "Context view broke");
    h.frame();
    h.brain.on("GET", "/api/lab/context", context_view());
    h.lab["runs"] = json!([{ "id": "lab-c", "kind": "context", "name": "Context", "state": "running", "progress": 40 }]);
    h.frame();
    h.settle();
    h.brain.clear();
    h.lab["runs"][0]["state"] = json!("done");
    h.frame();
    h.settle();
    assert_eq!(h.brain.calls("GET", "/api/lab/context").len(), 1, "a finished context job reloads the results");
    assert!(h.tool.view.is_object());
    h.tool.from = "qwen-4b".into();
    h.brain.fail("POST", "/api/lab/context/plan", 400, "Tick at least one size this brain can read.");
    h.with(|t, n| t.replan(n));
    assert_eq!(h.tool.plan["problems"][0], "Tick at least one size this brain can read.");
    h.brain.fail("POST", "/api/lab/context/use", 403, "Lab jobs can only be started on this computer.");
    h.with(|t, n| t.apply(n, 0));
    assert_eq!(h.tool.used, "Lab jobs can only be started on this computer.");
    h.brain.on("POST", "/api/lab/context/start", json!({ "ok": false, "why": "The Lab is off." }));
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.msg, "The Lab is off.");
    h.frame();
}

#[test]
fn context_math_matches_bob() {
    assert_eq!(math::k_label(131072), "128K");
    let m = math::meter(2.5 * GIB, 147456.0, 32768, "half", 16.0 * GIB, 32.0 * GIB);
    assert_eq!(m.place, math::Where::Card);
    assert_eq!(m.kv_gb, 4.8); // 147456 * 32768 * 34/32 bytes = 4.8 GiB
    let f = math::fits_answer("Qwen3.5 4B", 2.5 * GIB, 147456.0, Some(32768), "half", 16.0 * GIB, 32.0 * GIB);
    assert_eq!((f.card, f.all), (32768, 32768));
}

// ---- speculative decoding ----

fn turbo_view() -> Value {
    json!({
        "brains": [ { "id": "qwen-35b", "name": "Qwen3.6 35B", "family": "qwen", "mtp": false, "sizeGB": 20.1, "saved": { "on": true, "mtp": false, "draft": "qwen-1b", "max": 8 },
                      "drafts": [ { "id": "qwen-big", "name": "Qwen 8B", "sizeGB": 5.0, "fits": false, "needGB": 30.2 }, { "id": "qwen-1b", "name": "Qwen 1B", "sizeGB": 0.8, "fits": true, "needGB": 24.0 } ] },
                    { "id": "mimo", "name": "MiMo 7B", "family": "mimo", "mtp": true, "sizeGB": 4.4, "saved": null, "drafts": [] } ],
        "guess": [2, 4, 8, 16], "prompts": ["code", "prose"],
        "runs": [ { "at": 1, "when": "2026-11-30", "brain": { "id": "qwen-35b", "name": "Qwen3.6 35B" }, "guesser": { "id": "qwen-1b", "name": "Qwen 1B" }, "prompt": "code",
                    "rows": [ { "guess": 0, "label": "Off", "tps": 30.0, "accept": null, "same": true }, { "guess": 4, "label": "4 ahead", "tps": 52.5, "accept": 71, "same": true }, { "guess": 8, "label": "8 ahead", "tps": 45.0, "accept": 55, "same": false } ],
                    "best": { "guess": 4, "times": 1.75 }, "saw": "Fastest at 4 words ahead." } ]
    })
}

#[test]
fn turbo_picks_a_drafter_plans_starts_and_applies() {
    let mut h = ToolHarness::new(Turbo::default());
    h.brain.on("GET", "/api/lab/turbo", turbo_view());
    h.brain.on("POST", "/api/lab/turbo/plan", json!({ "problems": [], "notes": ["Helps most on code."] }));
    h.load();
    assert_eq!(h.brain.calls("GET", "/api/lab/turbo").len(), 1);
    h.frame();
    h.with(|t, n| t.select(n, "qwen-35b"));
    assert_eq!((h.tool.guesser.as_str(), h.tool.draft.as_str()), ("draft", "qwen-1b"), "the first draft that fits");
    assert_eq!(bodies(&h.brain, "/api/lab/turbo/plan")[0], json!({ "brain": "qwen-35b", "guesser": "draft", "draft": "qwen-1b", "guess": [2, 4, 8, 16], "prompt": "code" }));
    h.frame();
    h.with(|t, n| t.toggle_guess(n, 16, false));
    h.with(|t, n| t.toggle_guess(n, 2, false));
    h.with(|t, n| t.toggle_guess(n, 2, true));
    h.with(|t, n| t.set_prompt(n, "prose"));
    assert_eq!(bodies(&h.brain, "/api/lab/turbo/plan").last().unwrap(), &json!({ "brain": "qwen-35b", "guesser": "draft", "draft": "qwen-1b", "guess": [2, 4, 8], "prompt": "prose" }));

    h.brain.on("POST", "/api/lab/turbo/start", json!({ "needUnload": true, "names": ["Chat model"] }));
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.unload, Some(vec!["Chat model".to_string()]));
    h.frame();
    h.tool.not_now();
    assert_eq!(h.tool.unload, None);
    h.with(|t, n| t.start(n, true));
    assert_eq!(bodies(&h.brain, "/api/lab/turbo/start")[1], json!({ "brain": "qwen-35b", "guesser": "draft", "draft": "qwen-1b", "guess": [2, 4, 8], "prompt": "prose", "unload": true }));

    h.brain.on("POST", "/api/lab/turbo/use", json!({ "line": "MTP is on for Qwen3.6 35B." }));
    h.with(|t, n| t.apply(n, 0, 4));
    assert_eq!(bodies(&h.brain, "/api/lab/turbo/use"), vec![json!({ "brain": "qwen-35b", "guesser": "draft", "draft": "qwen-1b", "guess": 4 })]);
    assert_eq!(h.tool.used, "MTP is on for Qwen3.6 35B.");
    h.with(|t, n| t.turn_off(n));
    assert_eq!(bodies(&h.brain, "/api/lab/turbo/use")[1], json!({ "brain": "qwen-35b", "off": true }));
    h.tool.pick.insert(0, 1);
    h.frame();

    // A model with its own MTP head uses it.
    h.with(|t, n| t.select(n, "mimo"));
    assert_eq!(h.tool.guesser, "own");
    h.with(|t, n| t.set_guesser(n, "draft:qwen-1b"));
    assert_eq!((h.tool.guesser.as_str(), h.tool.draft.as_str()), ("draft", "qwen-1b"));
    h.frame();
}

#[test]
fn turbo_reloads_when_its_job_ends_and_shows_errors() {
    let mut h = ToolHarness::new(Turbo::default());
    h.brain.fail("GET", "/api/lab/turbo", 500, "Turbo view broke");
    h.load();
    assert_eq!(h.tool.msg, "Turbo view broke");
    h.frame();
    h.brain.on("GET", "/api/lab/turbo", turbo_view());
    h.lab["runs"] = json!([{ "id": "lab-t", "kind": "turbo", "name": "MTP", "state": "running", "progress": 10 }]);
    h.frame(); h.settle();
    h.brain.clear();
    h.lab["runs"][0]["state"] = json!("failed");
    h.frame(); h.settle();
    assert_eq!(h.brain.calls("GET", "/api/lab/turbo").len(), 1);
    h.tool.from = "qwen-35b".into();
    h.brain.on("POST", "/api/lab/turbo/plan", json!({ "problems": ["Pick a draft brain."], "notes": [] }));
    h.with(|t, n| t.replan(n));
    h.frame();
    h.brain.fail("POST", "/api/lab/turbo/start", 400, "The Lab is already busy with a job.");
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.msg, "The Lab is already busy with a job.");
    h.brain.on("POST", "/api/lab/turbo/use", json!({ "ok": false, "why": "Pick a draft brain." }));
    h.with(|t, n| t.apply(n, 0, 8));
    assert_eq!(h.tool.used, "Pick a draft brain.");
    h.frame();
}

#[test]
fn the_three_tools_open_in_the_lab_page() {
    let mut h = Harness::new();
    for id in ["ladder", "context", "turbo"] { h.open(id); h.frame(); }
    assert_eq!(h.brain.calls("GET", "/api/lab/context").len(), 1);
    assert_eq!(h.brain.calls("GET", "/api/lab/turbo").len(), 1);
}

#[test]
fn ladder_shows_kld_and_the_quality_bar() {
    let l = json!({ "brain": { "name": "Gemma" }, "kldVs": "BF16", "bar": { "pass": 3, "check": 5 }, "rows": [
        { "label": "Q8", "sizeGB": 1.1, "score": 71, "tps": 88.5, "ppl": 10.1, "rel": 1.0, "verdict": "same quality", "kld": 0.0012, "sameTop": 99.1, "step": 1.0, "bar": "passes" },
        { "label": "Q4", "sizeGB": 0.6, "score": 66, "tps": 120, "ppl": 10.5, "rel": 1.04, "verdict": "a little worse", "kld": 0.031, "sameTop": 95.0, "step": 3.96, "bar": "jobs check" },
        { "label": "Q2", "sizeGB": 0.4, "score": 40, "tps": 150, "ppl": 14.0, "rel": 1.39, "verdict": "falls apart", "kld": null, "sameTop": null, "step": 33.33, "bar": "fails" } ] });
    let t = ladder::ladder_table(&l);
    assert_eq!(&t.head[7..], ["KLD vs BF16", "Same top token", "PPL vs level above", "Quality bar"]);
    assert_eq!(&t.rows[1][7..], ["0.0310", "95.0%", "+4.0%", "Needs a jobs check"]);
    assert_eq!(&t.rows[2][7..], ["-", "-", "+33.3%", "Fails"]);
    assert!(t.note.contains("at most 3% worse") && t.note.contains("up to 5%"), "{}", t.note);
    assert_eq!(ladder::bar_line(t_rows(&l)), "Q4 needs a held-out jobs check before use: run Held-out jobs on it in Benchmarks. Quality bar: Q2 fails (too much worse than the level above).");
    // An older ladder, with no KLD and no bar, keeps its seven columns.
    let old = json!({ "brain": { "name": "Old" }, "rows": [{ "label": "Q8", "ppl": 10.1 }] });
    assert_eq!(ladder::ladder_table(&old).head.len(), 7);
}

fn t_rows(l: &Value) -> &[Value] { l["rows"].as_array().unwrap() }
