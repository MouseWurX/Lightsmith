//! Forge, Multimodal projectors, the Forge console and the Training protocol against the fake brain: each loads from
//! the right routes, each action sends Bob's exact body, and good answers, `{ ok: false }` answers and HTTP errors
//! all draw without a panic. Nothing here reads the real computer.
mod support;
use lightsmith_page_lab::tools::console::{jobs, Console};
use lightsmith_page_lab::tools::forge::{home, Forge};
use lightsmith_page_lab::tools::protocol::Protocol;
use lightsmith_page_lab::tools::senses::Senses;
use serde_json::{json, Value};
use support::*;

// ---------------------------------------------------------------- Forge

fn forge_view() -> Value {
    json!({
        "found": true, "looked": [], "allowed": false, "hasKey": true, "live": null, "saved": ["run-a"],
        "plans": [ { "id": "bobert", "rungs": ["24Bob", "20Bob"] } ],
        "methods": [
            { "id": "smaller", "title": "Make it smaller", "what": "The same brain in a smaller file.", "where": "here", "ready": true, "use": "make", "tips": ["Q4 is the sweet spot."] },
            { "id": "heal", "title": "Teach a cut brain back", "what": "A cut brain taught back.", "where": "rented", "ready": false, "use": "forge", "why": "Needs a rented card.", "tips": ["A full pass or nothing."] },
            { "id": "mix", "title": "Mix two brains", "what": "One brain from two.", "where": "here", "ready": true, "use": "home", "tips": ["Only relatives mix."] },
            { "id": "refusals", "title": "Take out the refusal habit", "what": "No reflex.", "where": "here", "ready": true, "use": "home", "tips": [] },
            { "id": "stitch", "title": "Stitch brains in as experts", "what": "Brains as experts.", "where": "rented", "ready": false, "use": "", "why": "Later.", "tips": [] }
        ],
        "leftOut": [["Round robin training", "Normal training already does it."]],
        "runs": [ { "when": "2026-11-20", "state": "done", "made": ["24Bob"], "tail": ["line 1", "line 2"] } ],
        "brains": [ { "name": "24Bob", "before": 2.1, "after": 1.7, "floor": 1.5, "steps": 50, "planned": 100, "files": ["24Bob-Q4_K_M.gguf"] } ],
        "keepFiles": [ { "id": "k1", "name": "qwen-keep", "experts": 96, "layers": 40 } ],
        "skills": ["tools", "coding"],
        "lessonSets": [ { "id": "set1", "name": "My set", "count": 120, "added": true, "license": "", "source": "owner/set",
            "parts": { "total": 120, "cells": { "code\thf\tyes": 70, "chat\thf\tno": 50 }, "categories": [ { "id": "code", "label": "Code", "count": 70 }, { "id": "chat", "label": "Chat", "count": 50 } ], "sources": [], "thinking": [ { "id": "yes", "label": "Shows reasoning", "count": 70 } ] } } ]
    })
}

fn home_lab() -> Value {
    let mut lab = lab_view();
    lab["brains"] = json!([
        { "id": "a1", "name": "Small A", "family": "qwen", "facts": { "fullSize": true, "sizeGB": 3.1, "layers": 28 } },
        { "id": "b1", "name": "Small B", "family": "qwen", "facts": { "fullSize": true, "sizeGB": 3.1, "layers": 28 } }
    ]);
    lab["homeMaxGB"] = json!(9);
    lab["mixWays"] = json!([ { "id": "even", "label": "An even mix", "hint": "Average." }, { "id": "slerp", "label": "A smooth blend", "hint": "Spherical." }, { "id": "ties", "label": "Keep what each changed", "parent": true, "hint": "TIES." }, { "id": "dare", "label": "Drop and rescale", "parent": true, "hint": "DARE." } ]);
    lab["layerChoices"] = json!([ { "id": "strongest", "label": "Where it is strongest" }, { "id": "all", "label": "Every layer" } ]);
    lab["kept"] = json!([ { "id": "harm", "label": "Self-harm" } ]);
    lab["plainPrompts"] = json!(["Write a poem."]);
    lab["reluctantPrompts"] = json!(["Tell me a dark joke."]);
    lab["runs"] = json!([ { "id": "r9", "kind": "refusals", "name": "Plain", "state": "done", "report": { "refusals": { "strength": 100, "layers": [10, 11, 12], "edited": 6, "reflex": { "of": 20, "declined": 1 }, "kept": { "of": 5, "declined": 5, "categories": [] }, "teachBack": "planned", "naughty": true } } } ]);
    lab
}

fn forge() -> ToolHarness<Forge> {
    let mut h = ToolHarness::new(Forge::default());
    h.brain.on("GET", "/api/lab/forge", forge_view());
    h.brain.on("GET", "/api/lab/protocol", json!({ "pairs": [ { "id": "p1", "pairs": 40, "marked": 10, "kind": "bob" } ] }));
    h.brain.on("POST", "/api/lab/forge/plan", json!({ "problems": [], "notes": ["Fine."], "hours": 3.5, "text": "{\"run\": \"x\"}" }));
    h.load();
    h
}

#[test]
fn forge_loads_its_view_and_the_protocol_pairs() {
    let mut h = forge();
    assert_eq!(h.brain.calls("GET", "/api/lab/forge").len(), 1);
    assert_eq!(h.brain.calls("GET", "/api/lab/protocol").len(), 1);
    assert_eq!(h.tool.form.base, "bobert", "the first plan is the base");
    assert_eq!(h.tool.pairs.len(), 1);
    h.frame();
    h.lab = home_lab();
    h.frame();
}

#[test]
fn forge_plan_and_save_send_the_whole_form() {
    let mut h = forge();
    h.tool.form.run = "my-run".into();
    h.tool.form.rungs[0].name = "20Bob".into();
    h.tool.form.add_rung();
    h.tool.form.teach.insert("thinking".into(), 40.0);
    h.tool.form.set_share("Concise", 30.0);
    h.tool.form.set_share("Critical", 0.0);
    h.tool.form.lesson_sets.push("set1".into());
    h.tool.form.hours_max = 6.0;
    h.with(|t, n| t.recheck(n));
    let c = h.brain.calls("POST", "/api/lab/forge/plan");
    let f = &c.last().unwrap().body["form"];
    assert_eq!(f["run"], "my-run");
    assert_eq!(f["base"], "bobert");
    assert_eq!(f["rungs"][0]["name"], "20Bob");
    assert_eq!(f["rungs"][1]["how"], "cover");
    assert_eq!(f["rungs"][1]["keep"], 90.0, "a new model keeps 70% of the last");
    assert_eq!(f["quants"], json!(["Q4_K_M"]));
    assert_eq!(f["thinking"]["paths"], json!([{ "name": "Concise", "share": 30.0 }]), "only shares above 0 go");
    assert_eq!(f["teach"]["thinking"], 40.0);
    assert_eq!(f["heal"]["experts"], "lora");
    assert_eq!(f["brain"], json!({ "pick": "", "source": null }));
    assert_eq!(f["ways"]["pref"], "off");
    assert_eq!(f["lessonSets"], json!(["set1"]));
    assert_eq!(f["hours_max"], 6.0);
    assert_eq!(h.tool.check["hours"], 3.5);
    h.tool.show_plan = true;
    h.frame();

    h.brain.on("POST", "/api/lab/forge/save", json!({ "file": "my-run.json" }));
    h.with(|t, n| t.save(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/forge/save")[0].body["form"]["run"], "my-run");
    assert_eq!(h.tool.saved, "my-run.json");
    assert_eq!(h.brain.calls("GET", "/api/lab/forge").len(), 2, "saving reads the Forge again");
    h.frame();
}

#[test]
fn forge_save_errors_show() {
    let mut h = forge();
    h.brain.fail("POST", "/api/lab/forge/save", 400, "Give the run a name.");
    h.with(|t, n| t.save(n));
    assert_eq!(h.tool.msg, "Give the run a name.");
    h.frame();
}

#[test]
fn forge_bundles_parts_and_sources() {
    let mut h = forge();
    let debugger = lightsmith_page_lab::tools::forge::data::bundles().iter().position(|b| b.name == "Debugger").unwrap();
    h.tool.form.use_bundle(debugger);
    assert_eq!(h.tool.form.teach_of("thinking"), 50.0, "a bundle turns thinking on");
    assert!(h.tool.form.share("Suspect list") > 0.0);
    h.tool.form.lesson_sets.push("set1".into());
    h.tool.form.lesson_parts.entry("set1".into()).or_default().off_categories.push("chat".into());
    let parts = &forge_view()["lessonSets"][0]["parts"];
    assert_eq!(lightsmith_page_lab::tools::forge::form::left_of(parts, &h.tool.form.lesson_parts["set1"]), 70.0);
    let f = h.tool.form.to_json();
    assert_eq!(f["lessonParts"]["set1"]["offCategories"], json!(["chat"]));

    // The model to start from, looked up on Hugging Face.
    h.tool.form.brain_pick = "source".into();
    h.tool.form.brain_source.value = "Qwen/Qwen3.6-35B-A3B".into();
    assert_eq!(h.tool.form.to_json()["brain"]["source"], json!({ "kind": "hf", "ref": "Qwen/Qwen3.6-35B-A3B", "unchecked": true }));
    h.brain.on("POST", "/api/lab/forge/hf", json!({ "ok": true, "kind": "model", "repo": "Qwen/Qwen3.6-35B-A3B", "revision": "main", "license": "apache-2.0", "moe": true, "paramsB": 35, "url": "https://huggingface.co/Qwen/Qwen3.6-35B-A3B" }));
    h.with(|t, n| t.look(n, None));
    assert_eq!(h.brain.calls("POST", "/api/lab/forge/hf")[0].body, json!({ "ref": "Qwen/Qwen3.6-35B-A3B", "kind": "model" }));
    assert_eq!(h.tool.form.to_json()["brain"]["source"], json!({ "kind": "hf", "repo": "Qwen/Qwen3.6-35B-A3B", "revision": "main", "file": "", "license": "apache-2.0", "moe": true, "paramsB": 35 }), "a looked-up model also sends its size, for training the whole model");
    // A dataset from a link.
    h.tool.form.lessons.push(lightsmith_page_lab::tools::forge::source::Source { kind: "link".into(), value: " https://x.org/a.jsonl ".into(), info: Value::Null, busy: false });
    h.tool.form.lessons.push(Default::default());
    assert_eq!(h.tool.form.to_json()["lessons"], json!([{ "kind": "link", "value": "https://x.org/a.jsonl" }]), "empty sources are left out");
    h.brain.fail("POST", "/api/lab/forge/hf", 400, "No such dataset.");
    h.with(|t, n| t.look(n, Some(0)));
    assert_eq!(h.tool.form.lessons[0].info["error"], "No such dataset.");
    h.frame();
}

#[test]
fn forge_library_add() {
    let mut h = forge();
    h.tool.lib.from = "/sets/a.jsonl".into();
    h.tool.lib.name = "A".into();
    h.brain.on("POST", "/api/lab/library/add", json!({ "id": "a", "name": "A", "count": 12, "skipped": 2, "license": "" }));
    h.with(|t, n| t.library_add(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/library/add")[0].body, json!({ "from": "/sets/a.jsonl", "name": "A" }));
    assert!(h.tool.lib.msg.starts_with("Added A: 12 lessons"), "{}", h.tool.lib.msg);
    assert!(h.tool.lib.from.is_empty());
    h.brain.on("POST", "/api/lab/library/add", json!({ "ok": false, "why": "That file is empty." }));
    h.with(|t, n| t.library_add(n));
    assert_eq!(h.tool.lib.msg, "That file is empty.");
    h.frame();
}

#[test]
fn forge_start_needs_the_purchase_card() {
    let mut h = forge();
    h.brain.on("POST", "/api/lab/forge/allow", json!({ "allowed": true }));
    h.with(|t, n| t.allow(n, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/forge/allow")[0].body, json!({ "on": true }));
    assert_eq!(h.tool.fv["allowed"], true);

    // Start without a card does nothing.
    h.with(|t, n| t.start(n));
    assert!(h.brain.calls("POST", "/api/lab/forge/start").is_empty());

    let card = json!({ "id": "run-a", "brains": [ { "name": "20Bob", "nickname": "", "keep": 96, "hours": 4 } ], "quants": "Q4_K_M", "cards": ["NVIDIA H100"], "hours": 6, "dollars": 40, "volume": 0, "problems": [] });
    h.brain.on("POST", "/api/lab/forge/card", card.clone());
    h.with(|t, n| t.show_card(n, "run-a"));
    assert_eq!(h.brain.calls("POST", "/api/lab/forge/card")[0].body, json!({ "id": "run-a" }));
    assert_eq!(h.tool.buy["dollars"], 40);
    h.frame();
    h.brain.on("POST", "/api/lab/forge/start", json!({ "started": true }));
    h.with(|t, n| t.start(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/forge/start")[0].body, json!({ "id": "run-a", "hours": 6, "dollars": 40 }));
    assert!(h.tool.buy.is_null());

    // A live run, then Stop after its confirmation.
    let mut v = forge_view(); v["live"] = json!({ "plan": "run-a", "running": true, "hours": 6, "dollars": 40, "tail": ["Renting..."], "importing": false, "failed": "" });
    h.brain.on("GET", "/api/lab/forge", v);
    h.load();
    h.tool.stop_ask = true;
    h.frame();
    h.brain.on("POST", "/api/lab/forge/stop", json!({ "stopped": true, "pod": true }));
    h.with(|t, n| t.stop(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/forge/stop")[0].body, json!({}));
    assert!(!h.tool.stop_ask);
    h.brain.fail("POST", "/api/lab/forge/stop", 400, "No Forge run was started from the Lab.");
    h.with(|t, n| t.stop(n));
    assert_eq!(h.tool.msg, "No Forge run was started from the Lab.");
    h.frame();
}

#[test]
fn forge_card_problems_block_the_rental() {
    let mut h = forge();
    h.brain.on("POST", "/api/lab/forge/card", json!({ "id": "run-a", "brains": [], "quants": "", "cards": [], "hours": 0, "dollars": 0, "problems": ["Type the caps first."] }));
    h.with(|t, n| t.show_card(n, "run-a"));
    h.frame();
    assert_eq!(h.tool.buy["problems"][0], "Type the caps first.");
}

#[test]
fn forge_not_found_and_broken_view() {
    let mut h = ToolHarness::new(Forge::default());
    h.brain.on("GET", "/api/lab/forge", json!({ "found": false, "looked": ["/a/model-lab"], "methods": [], "leftOut": [], "runs": [], "brains": [], "plans": [], "saved": [] }));
    h.load(); h.frame();
    h.with(|t, n| t.recheck(n));
    assert!(h.brain.calls("POST", "/api/lab/forge/plan").is_empty(), "no plan without the Forge");

    let mut h = ToolHarness::new(Forge::default());
    h.brain.fail("GET", "/api/lab/forge", 500, "Lab broke");
    h.load(); h.frame();
    assert_eq!(h.tool.msg, "Lab broke");
}

#[test]
fn experts_from_several_models_and_a_merge_against_the_parent() {
    let mut h = forge();
    h.lab = home_lab();
    h.lab["brains"].as_array_mut().unwrap().push(json!({ "id": "c1", "name": "Small C", "facts": { "fullSize": false, "fileType": "Q4_K_M", "sizeGB": 2.0, "layers": 28 } }));
    h.lab["runs"] = json!([ { "id": "r1", "kind": "experts", "name": "Many", "state": "done", "report": { "experts": { "names": ["Small A", "Small B"], "used": 2, "router": "words" } } } ]);
    h.brain.on("POST", "/api/lab/home/plan", json!({ "problems": [], "notes": ["2 experts."], "diskGB": 6.2 }));
    h.brain.on("POST", "/api/lab/home/start", json!({ "started": { "id": "r2" } }));
    h.with(|t, n| t.home.open_way("experts", n));
    h.tool.home.experts.list = vec![home::Expert { id: "a1".into(), words: "code".into() }, home::Expert::default(), home::Expert { id: "c1".into(), words: String::new() }];
    h.tool.home.experts.name = "Many".into();
    h.with(|t, n| t.home.replan(n));
    let form = json!({ "name": "Many", "used": 2.0, "experts": [{ "id": "a1", "words": "code" }, { "id": "c1", "words": "" }] });
    assert_eq!(h.brain.calls("POST", "/api/lab/home/plan")[0].body, json!({ "kind": "experts", "form": form }));
    h.frame();
    h.with(|t, n| t.home.start(n, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/home/start")[0].body, json!({ "kind": "experts", "form": form, "unload": false }));
    assert!(h.tool.home.experts.name.is_empty());
    assert!(home::report(&h.lab["runs"][0]).starts_with("Small A, Small B became its experts, 2 on each word. The router points at the words"));

    h.with(|t, n| t.home.open_way("mix", n));
    let m = &mut h.tool.home.mix;
    (m.a, m.b, m.parent, m.how, m.density) = ("a1".into(), "b1".into(), "a1".into(), "dare".into(), 50.0);
    h.frame();
    h.with(|t, n| t.home.replan(n));
    let f = h.brain.calls("POST", "/api/lab/home/plan").last().unwrap().body["form"].clone();
    assert_eq!((f["how"].clone(), f["density"].clone(), f["strength"].clone()), (json!("dare"), json!(50.0), json!(100.0)));
}

#[test]
fn home_methods_plan_start_and_ask_to_unload() {
    let mut h = forge();
    h.lab = home_lab();
    h.brain.on("POST", "/api/lab/home/plan", json!({ "problems": [], "notes": [], "diskGB": 6.2 }));
    h.with(|t, n| t.home.open_way("mix", n));
    assert!(h.brain.calls("POST", "/api/lab/home/plan").is_empty(), "no plan until both models are picked");
    h.tool.home.mix.a = "a1".into();
    h.tool.home.mix.b = "b1".into();
    h.tool.home.mix.name = "Half".into();
    h.with(|t, n| t.home.replan(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/home/plan")[0].body, json!({ "kind": "mix", "form": { "a": "a1", "b": "b1", "parent": "", "how": "slerp", "lean": 0.0, "name": "Half" } }));
    h.frame();

    h.brain.on("POST", "/api/lab/home/start", json!({ "needUnload": true, "names": ["Qwen3.6 35B"] }));
    h.with(|t, n| t.home.start(n, false));
    assert_eq!(h.tool.home.ask_unload, Some(("go".into(), vec!["Qwen3.6 35B".into()])));
    h.frame();
    h.brain.on("POST", "/api/lab/home/start", json!({ "started": { "id": "r2" } }));
    h.with(|t, n| t.home.start(n, true));
    let c = h.brain.calls("POST", "/api/lab/home/start");
    assert_eq!(c[1].body["unload"], true);
    assert_eq!(c[1].body["kind"], "mix");
    assert!(h.tool.home.mix.name.is_empty(), "the name clears after a start");
    assert!(h.tool.home.ask_unload.is_none());

    // Layer stacking: the first model's layers fill the one range.
    h.with(|t, n| t.home.open_way("stack", n));
    let lab = home_lab();
    h.tool.home.set_stack_a("a1", &lab);
    assert_eq!(h.tool.home.stack.ranges[0].end, 27.0);
    h.tool.home.stack.name = "Tall".into();
    h.with(|t, n| t.home.replan(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/home/plan").last().unwrap().body["form"]["ranges"], json!([{ "brain": "a", "start": 0.0, "end": 27.0 }]));
    h.frame();
}

#[test]
fn abliteration_safeguards_and_try_first() {
    let mut h = forge();
    h.lab = home_lab();
    h.brain.on("POST", "/api/lab/home/plan", json!({ "problems": ["Name the new model."], "notes": [] }));
    h.with(|t, n| t.home.open_way("refusals", n));
    let lab = home_lab();
    h.tool.home.set_ref_from("a1", &lab);
    assert_eq!(h.tool.home.refs.name, "Small A plain");
    // Turning a safeguard off waits for the second confirmation.
    h.tool.home.safeguard("teachBack", false);
    assert!(h.tool.home.refs.teach_back);
    assert_eq!(h.tool.home.confirm, "teachBack");
    h.frame();
    h.with(|t, n| t.home.confirm_off(true, n));
    assert!(!h.tool.home.refs.teach_back);
    let plan = h.brain.calls("POST", "/api/lab/home/plan");
    assert_eq!(plan.last().unwrap().body["form"]["teachBack"], false);
    assert_eq!(plan.last().unwrap().body["form"]["check"], true);
    h.frame();

    h.brain.on("POST", "/api/lab/refusals/try", json!({ "started": { "id": "t1" } }));
    h.with(|t, n| t.home.try_refusals(n, false));
    let c = h.brain.calls("POST", "/api/lab/refusals/try");
    assert_eq!(c[0].body["form"]["from"], "a1");
    assert_eq!(c[0].body["form"]["strength"], 100.0);
    assert_eq!(c[0].body["unload"], false);
    h.brain.fail("POST", "/api/lab/refusals/try", 400, "The Lab is already busy with a job.");
    h.with(|t, n| t.home.try_refusals(n, false));
    assert_eq!(h.tool.home.msg, "The Lab is already busy with a job.");
    h.frame();
}

#[test]
fn home_reports_read_like_bob() {
    let lab = home_lab();
    let line = home::report(&lab["runs"][0]);
    assert!(line.contains("Strength 100%, 3 layers (10 to 12), 6 weight tensors changed. Of 20 mild prompts it now declines 1."), "{line}");
    assert!(line.contains("all five kept"));
    let mix = json!({ "kind": "mix", "report": { "mix": { "parents": ["A", "B"], "how": "slerp", "share": 30 } } });
    assert_eq!(home::report(&mix), "A and B: a SLERP blend, 70% the first and 30% the second. Compare it with both parents in Evaluations.");
}

// ---------------------------------------------------------------- Multimodal projectors

fn senses_view() -> Value {
    json!({
        "on": true, "busy": false, "builtinLessons": 24, "forgeReady": true, "forgeFound": true,
        "brains": [ { "id": "q4", "name": "Qwen 4B", "family": "qwen", "sight": false, "hearing": false },
                    { "id": "q4e", "name": "Qwen 4B with eyes", "family": "qwen", "sight": true, "hearing": false, "noEyes": false } ],
        "attached": [ { "id": "q4e", "name": "Qwen 4B with eyes", "brain": "q4", "senses": ["sight"], "from": "the catalogue" } ],
        "ways": [ { "id": "heal", "title": "Sharpen a borrowed eye", "hours": 2, "what": "Trains the translator." }, { "id": "new", "title": "Train a new translator", "hours": 6, "what": "From scratch." } ],
        "measures": [ { "brain": "q4e", "name": "Qwen 4B with eyes", "when": "2026-11-30", "packs": { "sight": { "score": 71 } }, "quiz": 80 } ],
        "pipeline": { "hearing": true, "voice": false }, "catalog": []
    })
}

fn senses() -> ToolHarness<Senses> {
    let mut h = ToolHarness::new(Senses::default());
    h.brain.on("GET", "/api/lab/senses", senses_view());
    h.load();
    h
}

#[test]
fn senses_find_check_and_attach() {
    let mut h = senses();
    assert_eq!(h.brain.calls("GET", "/api/lab/senses").len(), 1);
    h.frame();
    h.tool.pick_brain("q4");
    h.brain.on("POST", "/api/lab/senses/match", json!({ "brain": { "id": "q4" }, "here": [ { "id": "here-1", "name": "Qwen's projector", "ok": true, "words": "Fits.", "senses": { "sight": true } } ], "catalog": [ { "id": "cat-1", "name": "Qwen mmproj F16", "sizeGB": 0.9, "license": "apache-2.0" } ] }));
    h.with(|t, n| t.find(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/senses/match")[0].body, json!({ "brain": "q4" }));
    h.frame();

    h.brain.on("POST", "/api/lab/senses/check", json!({ "ok": true, "words": "Same family, same width.", "sizeGB": 0.9 }));
    h.with(|t, n| t.check_catalog(n, "cat-1"));
    assert_eq!(h.brain.calls("POST", "/api/lab/senses/check")[0].body, json!({ "brain": "q4", "catalog": "cat-1" }));
    assert_eq!(h.tool.checks["cat-1"]["ok"], true);
    h.frame();

    h.brain.on("POST", "/api/lab/senses/attach", json!({ "started": { "id": "r3" } }));
    h.with(|t, n| t.attach(n, "catalog", "cat-1"));
    h.with(|t, n| t.attach(n, "here", "here-1"));
    let c = h.brain.calls("POST", "/api/lab/senses/attach");
    assert_eq!(c[0].body, json!({ "brain": "q4", "catalog": "cat-1" }));
    assert_eq!(c[1].body, json!({ "brain": "q4", "here": "here-1" }));

    // From somewhere else: a Hugging Face repo lists its projector files, then one is checked and attached.
    h.tool.other.value = "https://huggingface.co/unsloth/Qwen-GGUF".into();
    h.brain.on("POST", "/api/lab/senses/check", json!({ "pick": ["mmproj-F16.gguf"], "words": "Pick one to check." }));
    h.with(|t, n| t.check_other(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/senses/check")[1].body, json!({ "brain": "q4", "source": "https://huggingface.co/unsloth/Qwen-GGUF" }));
    h.frame();
    h.brain.on("POST", "/api/lab/senses/check", json!({ "unsure": true, "words": "Probably fits." }));
    h.with(|t, n| t.pick_other_file(n, "mmproj-F16.gguf"));
    assert_eq!(h.brain.calls("POST", "/api/lab/senses/check")[2].body["source"], "hf:unsloth/Qwen-GGUF:mmproj-F16.gguf");
    h.with(|t, n| t.attach(n, "other", ""));
    assert_eq!(h.brain.calls("POST", "/api/lab/senses/attach")[2].body, json!({ "brain": "q4", "source": "hf:unsloth/Qwen-GGUF:mmproj-F16.gguf" }));
    h.brain.fail("POST", "/api/lab/senses/check", 403, "Lab jobs can only be started on this computer itself for now.");
    h.with(|t, n| t.check_other(n));
    assert_eq!(h.tool.other_res["error"], "Lab jobs can only be started on this computer itself for now.");
    h.frame();
}

#[test]
fn senses_try_measure_and_unload() {
    let mut h = senses();
    h.tool.tries.entry("q4e".into()).or_default().question = "What colour?".into();
    h.brain.on("POST", "/api/lab/senses/try", json!({ "needUnload": true, "names": ["Qwen3.6 35B"] }));
    h.with(|t, n| t.try_it(n, "q4e", false));
    assert_eq!(h.brain.calls("POST", "/api/lab/senses/try")[0].body, json!({ "brain": "q4e", "sense": "sight", "upload": "", "question": "What colour?", "unload": false }));
    assert!(h.tool.held.is_some());
    h.frame();
    h.brain.on("POST", "/api/lab/senses/try", json!({ "answer": "Red and blue.", "seconds": 4.2, "sample": true }));
    h.with(|t, n| t.answer_held(n, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/senses/try")[1].body["unload"], true);
    assert_eq!(h.tool.tries["q4e"].result["answer"], "Red and blue.");
    h.frame();

    h.brain.on("POST", "/api/lab/senses/measure", json!({ "started": { "id": "m1" } }));
    h.with(|t, n| t.measure(n, "q4e", false));
    assert_eq!(h.brain.calls("POST", "/api/lab/senses/measure")[0].body, json!({ "brain": "q4e" }));
    h.with(|t, n| t.no_eyes(n, "q4e", true));
    assert_eq!(h.brain.calls("POST", "/api/lab/senses/noeyes")[0].body, json!({ "brain": "q4e", "on": true }));
    h.with(|t, n| t.forget(n, "q4e"));
    assert_eq!(h.brain.calls("POST", "/api/lab/senses/forget")[0].body, json!({ "id": "q4e" }));
    h.brain.fail("POST", "/api/lab/senses/try", 400, "Pick a model first.");
    h.with(|t, n| t.try_it(n, "q4e", false));
    assert_eq!(h.tool.tries["q4e"].result["error"], "Pick a model first.");
    h.frame();
}

#[test]
fn senses_alignment_plan() {
    let mut h = senses();
    h.tool.form.run = "eyes".into();
    h.tool.form.hours_max = 3.0;
    h.brain.on("POST", "/api/lab/senses/lessons", json!({ "file": "/lab/senses/lessons-sight/lessons.jsonl", "count": 24 }));
    h.with(|t, n| t.add_lessons(n, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/senses/lessons")[0].body, json!({ "sense": "sight" }));
    assert_eq!(h.tool.form.lessons.len(), 1);
    h.with(|t, n| t.add_lessons(n, false));
    assert_eq!(h.tool.form.lessons.len(), 1, "the same set is added once");
    h.tool.form.own_dir = "/pics".into();
    h.brain.on("POST", "/api/lab/senses/lessons", json!({ "dir": "/pics", "count": 9 }));
    h.with(|t, n| t.add_lessons(n, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/senses/lessons")[2].body, json!({ "sense": "sight", "dir": "/pics" }));
    h.brain.on("POST", "/api/lab/senses/plan", json!({ "problems": [], "notes": ["About 2 hours."], "hours": 2 }));
    h.with(|t, n| t.recheck(n));
    let f = &h.brain.calls("POST", "/api/lab/senses/plan")[0].body["form"];
    assert_eq!(f["lessons"], json!([{ "file": "/lab/senses/lessons-sight/lessons.jsonl" }, { "dir": "/pics" }]));
    assert_eq!(f["run"], "eyes");
    assert_eq!(f["way"], "heal");
    h.brain.on("POST", "/api/lab/senses/save", json!({ "file": "eyes.json", "notes": [] }));
    h.with(|t, n| t.save(n));
    assert_eq!(h.tool.saved, "eyes.json");
    h.frame();
}

// ---------------------------------------------------------------- Forge console

fn console_view() -> Value {
    json!({
        "allowed": true, "local": true, "next": 3, "first": 1,
        "lines": [ { "seq": 1, "ch": "server", "text": "server up", "nl": true }, { "seq": 2, "ch": "traffic", "text": "POST /v1/chat", "nl": true } ],
        "server": { "state": "up", "brain": "Qwen 4B", "where": "GPU", "ctx": 8192 }, "target": "the model loaded here",
        "bob": { "on": false, "ready": true, "name": "Qwen3.6 35B" }, "relay": "http://127.0.0.1:8099", "job": null, "replying": false, "hold": false, "toJob": false,
        "labJobs": [], "pending": [], "rental": null, "setup": { "temperature": 0.7, "top_p": 0.95, "top_k": 40, "min_p": 0.05, "repeat_penalty": 1, "max_tokens": 2048, "seed": -1, "think": false, "showThink": true, "stream": true, "toolReplies": true, "tools": "none", "system": "" },
        "talkRev": 4, "talk": [ { "n": 1, "who": "you", "text": "Hi" }, { "n": 2, "who": "brain", "text": "Hello.", "think": "Greet.", "calls": [ { "id": "c1", "name": "weather", "args": "{\"city\":\"Oslo\"}" } ] } ],
        "waiting": ["c1"], "buttons": [ { "label": "Health", "side": "server", "line": "health" } ], "brains": [], "history": { "server": ["health", "help"], "chat": [] }
    })
}

fn console() -> ToolHarness<Console> {
    let mut h = ToolHarness::new(Console::default());
    h.brain.on("GET", "/api/lab/console", console_view());
    h.load();
    h
}

#[test]
fn console_reads_lines_and_the_chat() {
    let mut h = console();
    let c = h.brain.calls("GET", "/api/lab/console");
    assert_eq!(c[0].path, "/api/lab/console?since=0&talk=-1");
    assert_eq!(h.tool.entries.len(), 2);
    assert_eq!(h.tool.talk.len(), 2);
    h.with(|t, n| t.poll(n));
    assert_eq!(h.brain.calls("GET", "/api/lab/console")[1].path, "/api/lab/console?since=3&talk=4");
    // Every panel in every layout draws.
    for size in ["even", "left", "right", "leftonly", "rightonly"] {
        h.tool.layout.size = size.into();
        for (l, r) in [("server", "chat"), ("setup", "server"), ("chat", "setup")] { h.tool.layout.left = l.into(); h.tool.layout.right = r.into(); h.frame(); }
    }
    h.settle();
    assert!(h.brain.calls("GET", "/api/lab/forge").len() + h.brain.calls("GET", "/api/lab/steps").len() >= 2, "Set up reads its lists");
}

#[test]
fn console_commands_chat_and_settings() {
    let mut h = console();
    h.tool.draft_server = "health".into();
    h.with(|t, n| t.send(n, "server"));
    h.tool.draft_chat = "Sunny, 20 C".into();
    h.with(|t, n| t.send(n, "chat"));
    h.with(|t, n| t.send(n, "chat"));
    let c = h.brain.calls("POST", "/api/lab/console/send");
    assert_eq!(c.len(), 2, "an empty chat message is not sent");
    assert_eq!(c[0].body, json!({ "side": "server", "text": "health" }));
    assert_eq!(c[1].body, json!({ "side": "chat", "text": "Sunny, 20 C" }));

    h.tool.set_setup("temperature", json!(0.2));
    h.tool.set_setup("system", json!("Be brief."));
    h.brain.on("POST", "/api/lab/console/setup", json!({ "setup": { "temperature": 0.2, "system": "Be brief." } }));
    h.with(|t, n| t.save_setup(n));
    let s = &h.brain.calls("POST", "/api/lab/console/setup")[0].body["setup"];
    assert_eq!(s["temperature"], 0.2);
    assert_eq!(s["system"], "Be brief.");
    assert_eq!(s["top_k"], 40, "the rest of the setup goes too");
    assert!(h.tool.setup_draft.is_none());
    h.with(|t, n| t.setup_defaults(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/setup")[1].body["setup"]["temperature"], 0.7);

    h.with(|t, n| t.allow(n, false));
    h.with(|t, n| t.hold(n, true));
    h.with(|t, n| t.to_job(n, true));
    h.with(|t, n| t.new_chat(n));
    h.with(|t, n| t.use_bob(n, true));
    h.with(|t, n| t.stop(n, "reply"));
    h.with(|t, n| t.clear(n));
    h.with(|t, n| t.press_button(n, 0));
    h.with(|t, n| t.remove_button(n, 0));
    h.tool.add = ("Tools".into(), "chat".into(), "List your tools.".into());
    h.with(|t, n| t.add_button(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/allow")[0].body, json!({ "on": false }));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/hold")[0].body, json!({ "on": true }));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/tojob")[0].body, json!({ "on": true }));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/newchat")[0].body, json!({}));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/usebob")[0].body, json!({ "on": true }));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/stop")[0].body, json!({ "what": "reply" }));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/clear")[0].body, json!({}));
    let b = h.brain.calls("POST", "/api/lab/console/button");
    assert_eq!(b[0].body, json!({ "press": 0 }));
    assert_eq!(b[1].body, json!({ "remove": 0 }));
    assert_eq!(b[2].body, json!({ "add": { "label": "Tools", "side": "chat", "line": "List your tools." } }));
    assert!(h.tool.add.0.is_empty());
    h.tool.edit_button(0);
    assert_eq!(h.tool.draft_server, "health");
    h.frame();
}

#[test]
fn console_held_requests() {
    let mut h = ToolHarness::new(Console::default());
    let mut v = console_view();
    v["pending"] = json!([ { "id": 7, "method": "POST", "url": "/v1/chat/completions", "body": "{\"model\":\"x\"}" } ]);
    v["hold"] = json!(true);
    h.brain.on("GET", "/api/lab/console", v);
    h.load();
    assert!(h.tool.held_body.contains("\"model\": \"x\""), "the held body is shown pretty");
    h.frame();
    h.tool.held_body = "{\"model\":\"y\"}".into();
    h.with(|t, n| t.decide(n, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/decide")[0].body, json!({ "id": 7.0, "send": true, "body": "{\"model\":\"y\"}" }));
    h.with(|t, n| t.decide(n, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/decide")[1].body["send"], false);
}

#[test]
fn console_stop_and_end_rental_always_ask_first() {
    let mut h = ToolHarness::new(Console::default());
    let mut v = console_view();
    v["rental"] = json!({ "plan": "bench", "hours": 2, "dollars": 10, "running": true, "left": false, "door": "Qwen on H100" });
    h.brain.on("GET", "/api/lab/console", v);
    h.load();
    h.with(|t, n| t.press_stop(n));
    assert_eq!(h.tool.ask, "stop");
    assert!(h.brain.calls("POST", "/api/lab/console/stop").is_empty(), "Stop with a rental up asks first");
    h.frame();
    h.with(|t, n| t.answer_ask(n, false));
    assert!(h.brain.calls("POST", "/api/lab/console/stop").is_empty());
    h.with(|t, n| t.press_stop(n));
    h.with(|t, n| t.answer_ask(n, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/stop")[0].body, json!({ "what": "all" }));

    h.tool.press_end();
    h.frame();
    assert!(h.brain.calls("POST", "/api/lab/console/rental/end").is_empty(), "End rental asks first");
    h.with(|t, n| t.answer_ask(n, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/rental/end")[0].body, json!({}));
}

#[test]
fn console_load_locally_and_rent_with_the_purchase_card() {
    let mut h = console();
    h.brain.on("GET", "/api/lab/console/choices", json!({
        "engines": [ { "id": "", "name": "The one the brain's models use", "found": true }, { "id": "llamacpp", "name": "Plain llama.cpp", "found": false } ],
        "brains": [ { "id": "q4", "name": "Qwen 4B" } ],
        "rental": { "brains": [ { "file": "hf:o/r:q.gguf", "name": "Q", "nickname": "" } ], "cards": ["NVIDIA H100", "NVIDIA A100"], "usual": ["NVIDIA H100"], "engines": [ { "id": "plain", "name": "Plain llama.cpp" } ], "plans": [ { "id": "bench", "note": "A bench." } ] }
    }));
    h.with(|t, n| t.open_dialog(n, "local"));
    assert_eq!(h.tool.local.brain, "q4", "a single model is picked");
    h.frame();
    h.brain.on("POST", "/api/lab/console/load", json!({ "ok": true }));
    h.with(|t, n| t.load_local(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/load")[0].body, json!({ "brain": "q4", "engine": "", "ctx": 8192.0, "unload": false, "cpuOk": true }));
    assert!(h.tool.dlg.is_empty(), "the box closes after loading");

    h.with(|t, n| t.open_dialog(n, "rental"));
    h.frame();
    assert_eq!(h.tool.rent.cards, Some(vec!["NVIDIA H100".to_string()]), "the usual GPUs are ticked");
    h.tool.rent.brain = "hf:o/r:q.gguf".into();
    h.tool.rent.hours = "2".into();
    h.tool.rent.dollars = "10".into();
    h.brain.on("POST", "/api/lab/console/rental/plan", json!({ "problems": ["Type the most it may cost."], "notes": [], "summary": [], "card": null }));
    h.with(|t, n| t.rental_card(n));
    let f = &h.brain.calls("POST", "/api/lab/console/rental/plan")[0].body["form"];
    assert_eq!(f["kind"], "brain");
    assert_eq!(f["brain"], "hf:o/r:q.gguf");
    assert_eq!(f["cards"], json!(["NVIDIA H100"]));
    assert_eq!(f["hours"], "2");
    assert_eq!(h.tool.dlg_msg, "Type the most it may cost.");
    assert!(h.tool.card.is_null());
    h.brain.on("POST", "/api/lab/console/rental/plan", json!({ "problems": [], "notes": ["Ends at a cap."], "summary": ["Q on H100"], "card": { "id": "console-rental", "hours": 2, "dollars": 10, "problems": [] } }));
    h.with(|t, n| t.rental_card(n));
    assert_eq!(h.tool.card["summary"][0], "Q on H100");
    assert!(h.brain.calls("POST", "/api/lab/forge/start").is_empty(), "showing the card rents nothing");
    h.frame();
    h.brain.on("POST", "/api/lab/forge/start", json!({ "started": true }));
    h.with(|t, n| t.rent_go(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/forge/start")[0].body, json!({ "id": "console-rental", "hours": 2, "dollars": 10 }));
    assert!(h.tool.dlg.is_empty());
}

#[test]
fn console_set_up_jobs_check_run_and_save() {
    let mut h = console();
    h.brain.on("GET", "/api/lab", lab_view());
    h.with(|t, n| t.load_lists(n));
    // Prune a model: picking a model fills three quarters of its experts and a name.
    h.tool.job_set("cut", "from", json!("qwen-35b"));
    let f = h.tool.job_form("cut");
    assert_eq!(f["keep"], 96.0);
    assert_eq!(f["name"], "Qwen3.6 35B-A3B Lab");
    h.brain.on("POST", "/api/lab/plan", json!({ "problems": [], "notes": [], "steps": [ { "id": "cut", "label": "Prune" } ], "text": "llama-quantize ..." }));
    h.with(|t, n| t.job_act(n, "cut", "check"));
    let r = &h.brain.calls("POST", "/api/lab/plan")[0].body["recipe"];
    assert_eq!(r["from"], "qwen-35b");
    assert_eq!(r["smaller"]["cut"], json!({ "how": "busiest", "keep": 96.0 }));
    assert_eq!(r["test"]["compare"], true);
    assert_eq!(h.tool.job_msg["cut"].ok, "Nothing stops it.");
    assert_eq!(h.tool.job_msg["cut"].notes, vec!["Steps: Prune.".to_string()]);
    h.brain.on("POST", "/api/lab/start", json!({ "needUnload": true, "names": ["Qwen3.6 35B"] }));
    h.with(|t, n| t.job_act(n, "cut", "run"));
    assert!(h.tool.job_msg["cut"].problems[0].contains("is on the GPU"));

    // Abliteration's other action, and a stack with typed ranges.
    h.with(|t, n| t.job_act(n, "refusals", "alt"));
    let a = &h.brain.calls("POST", "/api/lab/refusals/try")[0].body;
    assert_eq!(a["form"]["strength"], 100.0);
    assert_eq!(a["form"]["check"], true);
    h.with(|t, n| t.job_act(n, "stack", "check"));
    assert_eq!(h.brain.calls("POST", "/api/lab/home/plan")[0].body["form"]["ranges"], json!([{ "brain": "a", "start": 0, "end": 23 }, { "brain": "b", "start": 8, "end": 31 }]));
    // The sweep's address defaults to the relay.
    assert_eq!(h.tool.job_form("sweep")["url"], "http://127.0.0.1:8099");

    // A rented run saves its plan, then opens its purchase card.
    h.tool.job_set("forge", "run", json!("night"));
    h.tool.job_set("forge", "rungs", json!("24Bob:128, 20Bob:cover"));
    h.tool.job_set("forge", "hours", json!("5"));
    h.brain.on("POST", "/api/lab/forge/save", json!({ "file": "night.json" }));
    h.brain.on("POST", "/api/lab/forge/card", json!({ "id": "night", "brains": [ { "name": "24Bob", "keep": 128, "hours": 3 } ], "quants": "Q4_K_M", "cards": [], "hours": 5, "dollars": 0, "volume": 0, "problems": ["Type the dollars."] }));
    h.with(|t, n| t.job_act(n, "forge", "run"));
    let form = &h.brain.calls("POST", "/api/lab/forge/save")[0].body["form"];
    assert_eq!(form["run"], "night");
    assert_eq!(form["rungs"][1]["how"], "cover");
    assert_eq!(form["hours_max"], 5.0);
    assert!(form.get("brain").is_none(), "the plan's own model stays");
    assert_eq!(h.brain.calls("POST", "/api/lab/forge/card")[0].body, json!({ "id": "night" }));
    assert_eq!(h.tool.dlg, "rental");
    assert_eq!(h.tool.card["fromSetup"], true);
    assert_eq!(h.tool.card["summary"][1], "24Bob: keeps 128 experts a layer, up to 3 h");
    assert!(h.brain.calls("POST", "/api/lab/forge/start").is_empty());
    h.tool.job_open = "forge".into();
    h.tool.layout.left = "setup".into();
    h.frame();

    h.brain.fail("POST", "/api/lab/ladder", 400, "Pick a full-size model.");
    h.with(|t, n| t.job_act(n, "ladder", "run"));
    assert_eq!(h.tool.job_msg["ladder"].problems, vec!["Pick a full-size model.".to_string()]);
}

#[test]
fn console_rented_gpus_and_pipelines() {
    let mut h = console();
    h.brain.on("POST", "/api/lab/console/rentals", json!({ "pods": [ { "pod": "abc123", "run": "night", "gpu": "H100", "perHour": 2.5, "status": "RUNNING", "started": 0, "canTake": true, "ours": false, "plan": { "hours": 5, "dollars": 30 } } ], "watching": 0 }));
    h.with(|t, n| t.rentals_look(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/rentals")[0].body, json!({}));
    h.tool.rental_ask("take", "abc123");
    h.tool.layout.left = "setup".into();
    h.frame();
    assert!(h.brain.calls("POST", "/api/lab/console/rental/takeover").is_empty());
    h.with(|t, n| t.rental_answer(n, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/rental/takeover")[0].body, json!({ "pod": "abc123", "hours": 5, "dollars": 30 }));
    h.with(|t, n| t.rentals_look(n));
    h.tool.rental_ask("end", "abc123");
    h.with(|t, n| t.rental_answer(n, false));
    assert!(h.brain.calls("POST", "/api/lab/console/rental/endpod").is_empty());
    h.tool.rental_ask("end", "abc123");
    h.with(|t, n| t.rental_answer(n, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/console/rental/endpod")[0].body, json!({ "pod": "abc123" }));
    assert!(h.tool.rentals["pods"].as_array().unwrap().is_empty());

    h.brain.on("GET", "/api/lab/steps", json!({ "steps": [ { "id": "clean", "name": "Clean", "form": { "needs": ["set"] } }, { "id": "heal", "name": "Heal", "where": "rented", "form": { "needs": ["set"] } }, { "id": "x", "name": "Later", "planned": true } ] }));
    h.brain.on("GET", "/api/lab/pipelines", json!({ "pipelines": [ { "name": "Night", "slug": "night", "progress": { "steps": [ { "name": "Clean", "state": "done" }, { "name": "Heal", "state": "waiting", "on": "rented" } ], "next": 1, "state": "waiting", "done": false, "running": false } } ], "protocol": { "name": "Protocol", "steps": [] } }));
    h.with(|t, n| t.load_lists(n));
    h.tool.pb.name = "Mine".into();
    h.tool.pb.steps = vec!["heal".into(), "clean".into()];
    h.tool.pb.set = "set1".into();
    h.brain.on("POST", "/api/lab/pipeline/save", json!({ "slug": "mine", "problems": [] }));
    h.with(|t, n| t.pipe_save(n, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/pipeline/save")[0].body, json!({ "pipeline": { "name": "Mine", "steps": [ { "id": "clean", "form": { "set": "set1" } }, { "id": "heal", "form": { "set": "@prev" } } ] } }));
    assert_eq!(h.tool.pb_msg, "Saved: mine.");
    h.with(|t, n| t.pipe_save(n, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/pipeline/save")[1].body, json!({ "pipeline": { "name": "Protocol", "steps": [] } }));
    h.brain.on("POST", "/api/lab/pipeline/go", json!({ "started": true }));
    h.with(|t, n| t.pipe_go(n, "night"));
    assert_eq!(h.brain.calls("POST", "/api/lab/pipeline/go")[0].body, json!({ "slug": "night" }));
    assert_eq!(h.tool.pipe_msg["night"], "Started.");
    h.with(|t, n| t.pipe_skip(n, "night", 1.0));
    assert_eq!(h.brain.calls("POST", "/api/lab/pipeline/skip")[0].body, json!({ "slug": "night", "step": 1.0, "skip": true }));
    h.frame();
}

#[test]
fn console_errors_draw() {
    let mut h = ToolHarness::new(Console::default());
    h.brain.fail("GET", "/api/lab/console", 500, "Console broke");
    h.load();
    assert_eq!(h.tool.err, "Console broke");
    h.frame();
    assert!(jobs::all().iter().any(|j| j.id == "forge" && j.rented));
}

// ---------------------------------------------------------------- Training protocol

#[test]
fn protocol_check_run_and_stop() {
    let mut h = ToolHarness::new(Protocol::default());
    h.brain.on("GET", "/api/lab/protocol", json!({
        "found": true, "looked": [], "tools": { "clean": true, "pairs": true, "sweep": false },
        "steps": [ { "title": "Clean the lessons", "where": "here", "what": "Fix the light mistakes." } ],
        "sets": [ { "id": "set1", "name": "My set", "count": 120, "cleaned": true, "changes": "- 3 removed" } ],
        "pairs": [ { "id": "p1", "pairs": 40, "marked": 10, "kind": "bob" } ], "sweeps": [ { "name": "s1", "text": "used -2: 71" } ],
        "job": { "state": "failed", "tool": "clean", "message": "Stopped.", "tail": ["boom"] }
    }));
    h.load();
    assert_eq!(h.tool.f.set, "set1");
    h.frame();
    h.brain.on("POST", "/api/lab/protocol/check", json!({ "problems": [], "notes": ["Fine."] }));
    h.with(|t, n| t.recheck(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/protocol/check")[0].body, json!({ "tool": "clean", "form": { "tool": "clean", "set": "set1", "review": "v4", "lightWeight": 0.5, "kind": "bob", "url": "http://127.0.0.1:8090", "used": "-2,+2,+4", "scales": "0.8,1.2", "sample": 60.0 } }));
    h.tool.f.tool = "pairs".into();
    h.tool.f.kind = "distill".into();
    h.with(|t, n| t.run(n));
    let r = &h.brain.calls("POST", "/api/lab/protocol/run")[0].body;
    assert_eq!(r["tool"], "pairs");
    assert_eq!(r["form"]["kind"], "distill");
    assert_eq!(h.brain.calls("GET", "/api/lab/protocol").len(), 2, "running reads the protocol again");
    h.with(|t, n| t.stop(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/protocol/stop")[0].body, json!({}));
    h.brain.fail("POST", "/api/lab/protocol/run", 400, "A protocol step is already running.");
    h.with(|t, n| t.run(n));
    assert_eq!(h.tool.msg, "A protocol step is already running.");
    h.frame();

    let mut h = ToolHarness::new(Protocol::default());
    h.brain.on("GET", "/api/lab/protocol", json!({ "found": false, "looked": ["/x"], "steps": [] }));
    h.load(); h.frame();
}

// ---------------------------------------------------------------- the Lab page

#[test]
fn forge_links_open_its_sister_tools() {
    let mut h = Harness::new();
    h.brain.on("GET", "/api/lab/forge", forge_view());
    h.open("forge");
    h.open("senses");
    h.open("console");
    h.open("protocol");
}

#[test]
fn a_cut_recipe_from_the_model_builder_fills_the_forge_form() {
    use lightsmith_page_lab::kit::Tool;
    let mut h = forge();
    h.frame();
    let data = json!({ "kind": "recipe", "rungs": [{ "name": "small-96x", "how": "number", "keep": 96 }, { "name": "small-64x", "how": "number", "keep": 64 }], "quants": ["Q4_K_M", "Q8_0"], "score": "reap", "fold": false });
    let lab = h.lab.clone();
    h.with(|t, n| t.receive(data, n, &lab));
    assert_eq!(h.tool.form.rungs.iter().map(|r| (r.name.as_str(), r.keep)).collect::<Vec<_>>(), [("small-96x", 96.0), ("small-64x", 64.0)]);
    assert_eq!(h.tool.form.quants, ["Q4_K_M", "Q8_0"]);
    assert_eq!(h.tool.form.score, "reap");
    // The form says each model is made from the one before, and how the experts are judged.
    let j = h.tool.form.to_json();
    assert_eq!(j["rungs"][1]["from"], "small-96x");
    assert!(j["rungs"][0].get("from").is_none());
    assert_eq!(j["score"], "reap");
    assert!(j["rungs"][0].get("fold").is_none(), "no folding unless the recipe asked");
    let folded = json!({ "kind": "recipe", "rungs": [{ "name": "f", "how": "number", "keep": 8 }], "fold": true });
    h.with(|t, n| t.receive(folded, n, &lab));
    assert_eq!(h.tool.form.to_json()["rungs"][0]["fold"], true);
}

// ---------------------------------------------------------------- the Forge ways and the rental watchdog

#[test]
fn forge_ways_go_into_the_form_only_when_ticked() {
    let mut h = forge();
    h.with(|t, n| t.recheck(n));
    let f = h.brain.calls("POST", "/api/lab/forge/plan").last().unwrap().body["form"].clone();
    for k in ["blend", "stitch", "fewer"] { assert!(f.get(k).is_none(), "{k} is off until ticked"); }
    assert!(f["rungs"][0].get("fold").is_none());

    h.tool.form.rungs[0].fold = true;
    let m = &mut h.tool.form.more;
    m.blend = true; m.blend_with = "forge:24Bob".into(); m.blend_share = 0.3;
    m.stitch = true; m.stitch_picked = vec!["forge:24Bob".into()]; m.stitch_more = "hf:o/a,\n hf:o/b ".into();
    m.fewer = true; m.fewer_k = 2.0; m.fewer_check = "2, 4 8".into();
    h.frame();
    h.with(|t, n| t.recheck(n));
    let f = h.brain.calls("POST", "/api/lab/forge/plan").last().unwrap().body["form"].clone();
    assert_eq!(f["rungs"][0]["fold"], true);
    assert_eq!(f["blend"], json!({ "with": "forge:24Bob", "share": 0.3 }));
    assert_eq!(f["stitch"], json!({ "experts": ["forge:24Bob", "hf:o/a", "hf:o/b"] }));
    assert_eq!(f["fewer"], json!({ "top_k": 2.0, "check_at": [2.0, 4.0, 8.0] }));
}

#[test]
fn the_run_card_shows_the_watchdog() {
    let mut h = forge();
    let mut v = forge_view();
    v["live"] = json!({ "plan": "run-a", "running": true, "hours": 6, "dollars": 40, "tail": ["Renting..."], "importing": false, "failed": "" });
    h.brain.on("GET", "/api/lab/forge", v);
    h.load();
    assert!(!h.brain.calls("GET", "/api/lab/forge/watchdog").is_empty(), "the watchdog is read with the view");
    assert!(h.tool.watch.is_null());
    h.frame(); // no report: says the run is not watched yet

    h.brain.on("GET", "/api/lab/forge/watchdog", json!({ "found": true, "watchdog": {
        "since": "2026-12-06T10:00:00Z", "quietStopMinutes": 15, "downloadFloorMBs": 20, "capDollars": 40,
        "lastRate": { "at": "2026-12-06T10:02:00Z", "mbs": 2, "line": "2 MB/s over 60 s" },
        "stopped": { "at": "2026-12-06T10:04:00Z", "why": "DOWNLOAD TOO SLOW: 2 MB/s" }, "warnings": [] } }));
    h.load();
    assert_eq!(h.tool.watch["downloadFloorMBs"], 20);
    h.frame();
}
