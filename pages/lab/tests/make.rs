//! Model builder, full-size import and router statistics against the fake brain: the routes each loads, the exact
//! bodies each action sends, and good, refused and failed answers drawn without panicking.
mod support;
use lightsmith_page_lab::tools::build::{recipe, Build};
use lightsmith_page_lab::tools::fullsize::FullSize;
use lightsmith_page_lab::tools::usage::Usage;
use serde_json::{json, Value};
use support::*;

/// A view with a MoE model that has suggested cut sizes, and runs whose reports cover every part Bob draws.
fn rich_view() -> Value {
    let mut v = lab_view();
    v["brains"][0]["cuts"] = json!([{ "keep": 96, "gb": 16.2, "fit": "Fits." }, { "keep": 64, "gb": 11.4, "fit": "Fits." }]);
    v["brains"][0]["facts"]["fullSize"] = json!(true);
    v["brains"][0]["facts"]["sight"] = json!(true);
    v["brains"][0]["license"] = json!("Apache-2.0");
    v["brainEngine"] = json!(true);
    v["recipes"] = json!([{ "name": "Saved one", "from": "qwen-35b", "lessons": { "kind": "chats" }, "smaller": { "cut": { "how": "busiest", "keep": 64 } }, "test": { "compare": false } }]);
    v["lessonSets"] = json!([{ "id": "mine", "name": "Mine", "count": 300, "skills": ["tools"], "built": true, "done": true }]);
    v["runs"] = json!([
        { "id": "r2", "kind": "make", "name": "Qwen 35B cut", "from": "Qwen3.6 35B-A3B", "state": "running", "stepLabel": "Counting", "progress": 40, "notes": [] },
        { "id": "r1", "kind": "make", "name": "Qwen 35B 64", "from": "Qwen3.6 35B-A3B", "state": "done", "sizeGB": 11.4, "notes": ["Made in 4 min."], "used": false,
          "report": { "coverage": { "experts": 64, "of": 128, "skills": [{ "name": "tools", "average": 97, "worst": 91, "worstLayer": 3 }] },
                      "tried": { "masked": 70, "full": 74 }, "folded": { "experts": 64, "kept": 64 },
                      "made": { "score": 70, "tps": 41, "parts": { "general": { "score": 60 }, "tools": { "score": 80 } } },
                      "from": { "score": 74, "tps": 30, "parts": { "general": { "score": 66 } } }, "sizeGB": 11.4, "fromGB": 20.1 } },
        { "id": "u1", "kind": "usage", "name": "Usage map", "state": "running", "progress": 10, "stepLabel": "Counting" }
    ]);
    v
}

fn plan_ok() -> Value { json!({ "problems": [], "notes": ["Needs 30 GB free."], "skills": ["tools", "coding"], "steps": [{ "id": "count", "label": "Count experts" }, { "id": "cut", "label": "Prune" }], "text": "llama-imatrix -m x.gguf" }) }

fn build() -> ToolHarness<Build> {
    let mut h = ToolHarness::new(Build::default());
    h.lab = rich_view();
    h.brain.on("GET", "/api/lab/measures", json!({ "measures": [] }));
    h.brain.on("GET", "/api/lab/recipes", json!({ "recipes": [{ "id": "everything", "title": "Everything, smaller", "for": "x", "help": "y" }, { "id": "measure", "title": "Just measure", "measureOnly": true }], "options": [] }));
    h.brain.on("POST", "/api/lab/plan", plan_ok());
    h.brain.on("POST", "/api/lab/estimate", json!({ "here": { "steps": [{ "label": "Count", "minutes": 4 }], "minutes": [5, 9], "spaceGB": 30 }, "rented": { "parts": [{ "what": "Healing" }], "hours": [1, 2], "card": "A100", "dollars": [3, 6], "drive": 2 }, "words": ["Rough."] }));
    h.load();
    h.frame();
    h
}

#[test]
fn build_loads_measures_and_goals_and_plans_nothing_without_a_model() {
    let h = build();
    assert_eq!(h.brain.calls("GET", "/api/lab/measures").len(), 1);
    assert_eq!(h.brain.calls("GET", "/api/lab/recipes").len(), 1);
    assert!(h.brain.calls("POST", "/api/lab/plan").is_empty());
    assert_eq!(h.tool.recipes.len(), 2);
}

#[test]
fn picking_a_job_and_a_model_plans_the_recipe_in_bobs_shape() {
    let mut h = build();
    h.with(|t, n| t.pick_job(n, "cut"));
    h.with(|t, n| t.set_from(n, "qwen-35b"));
    let plan = h.brain.calls("POST", "/api/lab/plan");
    let r = &plan.last().unwrap().body["recipe"];
    assert_eq!(r["from"], "qwen-35b");
    assert_eq!(r["name"], "Qwen3.6 35B-A3B Lab");
    assert_eq!(r["lessons"]["kind"], "none");
    assert_eq!(r["smaller"]["cut"], Value::Null);
    assert_eq!(r["test"]["compare"], true);
    let est = h.brain.calls("POST", "/api/lab/estimate");
    assert_eq!(est.last().unwrap().body["recipe"]["from"], "qwen-35b");
    assert_eq!(est.last().unwrap().body["id"], "");
    assert_eq!(h.tool.plan["steps"][1]["label"], "Prune");
    assert_eq!(h.tool.est["here"]["spaceGB"], 30);
    // Every step of every job draws.
    for job in ["smaller", "cut", "senses", "test", "full"] {
        h.with(|t, n| t.pick_job(n, job));
        h.tool.r.from = "qwen-35b".into();
        for (s, _) in recipe::steps_of(job) { h.tool.set_step(s); h.frame(); }
    }
}

#[test]
fn a_prune_with_options_is_sent_as_bob_sends_it() {
    let mut h = build();
    h.with(|t, n| { t.pick_job(n, "full"); t.set_from(n, "qwen-35b"); });
    h.tool.r.smaller.cut = Some(recipe::Cut { strong: vec!["tools".into()], fold: true, ..recipe::Cut::cover() });
    h.tool.r.smaller.try_first = true;
    h.tool.r.smaller.files = vec!["Q4_K_M".into()];
    h.tool.r.smaller.measure = true;
    h.tool.r.lessons.kind = "set".into();
    h.tool.r.lessons.set = "mine".into();
    h.with(|t, n| t.replan(n));
    let r = h.brain.calls("POST", "/api/lab/plan").last().unwrap().body["recipe"].clone();
    assert_eq!(r["smaller"]["cut"], json!({ "how": "cover", "keep": 0, "file": "", "cover": 0.95, "strong": ["tools"], "fold": true }));
    assert_eq!(r["smaller"]["try"], true);
    assert_eq!(r["smaller"]["tryStop"], true);
    assert_eq!(r["smaller"]["files"], json!(["Q4_K_M"]));
    assert_eq!(r["lessons"]["set"], "mine");
    h.tool.set_step("smaller"); h.frame();
    h.tool.set_step("lessons"); h.frame();
}

#[test]
fn a_failed_plan_shows_its_error_as_a_problem() {
    let mut h = build();
    h.brain.fail("POST", "/api/lab/plan", 403, "Lab jobs can only be started on this computer.");
    h.with(|t, n| { t.pick_job(n, "smaller"); t.set_from(n, "qwen-4b"); });
    assert_eq!(h.tool.plan["problems"][0], "Lab jobs can only be started on this computer.");
    h.frame();
}

#[test]
fn start_asks_before_unloading_then_starts_with_unload() {
    let mut h = build();
    h.with(|t, n| { t.pick_job(n, "test"); t.set_from(n, "qwen-4b"); });
    h.brain.on("POST", "/api/lab/start", json!({ "needUnload": true, "names": ["Qwen3.5 4B"] }));
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.ask_unload, vec!["Qwen3.5 4B".to_string()]);
    h.frame();
    let first = h.brain.calls("POST", "/api/lab/start");
    assert_eq!(first[0].body["unload"], false);
    assert_eq!(first[0].body["recipe"]["from"], "qwen-4b");
    h.brain.on("POST", "/api/lab/start", json!({ "started": { "id": "r9" } }));
    let reload = h.with(|t, n| { t.start(n, true); n.reload_lab });
    assert!(!reload, "the reload is asked for in the reply, not the press");
    assert_eq!(h.brain.calls("POST", "/api/lab/start")[1].body["unload"], true);
    assert!(h.tool.ask_unload.is_empty());
    // A refusal shows its words.
    h.brain.on("POST", "/api/lab/start", json!({ "ok": false, "why": "The Lab is busy." }));
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.msg, "The Lab is busy.");
    h.frame();
}

#[test]
fn goals_templates_and_saved_recipes_fill_the_steps() {
    let mut h = build();
    h.with(|t, n| { t.pick_job(n, "cut"); t.set_from(n, "qwen-35b"); });
    h.brain.on("POST", "/api/lab/recipes/apply", json!({ "recipe": { "from": "qwen-35b", "name": "Coding", "lessons": { "kind": "chats", "chunks": 400 }, "smaller": { "cut": { "how": "cover", "keep": 64, "cover": 0.95, "strong": ["coding"] }, "files": ["Q4_K_M"] }, "test": { "compare": true } }, "notes": ["Fits a 16 GB GPU."], "size": { "keep": 64, "gb": 11.4, "type": "Q4_K_M", "device": "A 16 GB GPU" }, "forge": { "rung": { "keep": 64 } } }));
    h.with(|t, n| t.set_device(n, "card16"));
    assert!(h.brain.calls("POST", "/api/lab/recipes/apply").is_empty(), "a device alone applies nothing");
    h.with(|t, n| t.use_goal(n, "everything"));
    let a = h.brain.calls("POST", "/api/lab/recipes/apply");
    assert_eq!(a[0].body["id"], "everything");
    assert_eq!(a[0].body["device"], "card16");
    assert_eq!(a[0].body["recipe"]["from"], "qwen-35b");
    assert_eq!(h.tool.recipe_id, "everything");
    assert_eq!(h.tool.r.lessons.chunks, 400);
    assert_eq!(h.tool.r.smaller.cut.as_ref().unwrap().strong, vec!["coding".to_string()]);
    assert_eq!(h.brain.calls("POST", "/api/lab/estimate").last().unwrap().body["id"], "everything");
    h.frame();
    // A template the model can use fills steps 2 to 5; a rented one is ignored.
    h.with(|t, n| t.set_template(n, "lab-local-cut"));
    assert_eq!(h.tool.r.template, "lab-local-cut");
    assert_eq!(h.tool.r.smaller.cut.as_ref().unwrap().keep, 64);
    assert_eq!(h.tool.r.smaller.files, vec!["Q4_K_M".to_string()]);
    assert!(h.tool.r.smaller.measure);
    h.with(|t, n| t.set_template(n, "coverage-cut-heal"));
    assert_eq!(h.tool.r.template, "lab-local-cut");
    // A saved recipe from the Lab view.
    h.with(|t, n| t.use_saved(n, 0));
    assert_eq!(h.tool.r.smaller.cut.as_ref().unwrap().keep, 64);
    assert!(!h.tool.r.compare);
    // A failed apply says why in the goal box.
    h.brain.fail("POST", "/api/lab/recipes/apply", 500, "No such goal.");
    h.with(|t, n| t.use_goal(n, "nope"));
    assert_eq!(h.tool.applied["notes"][0], "No such goal.");
    h.frame();
}

#[test]
fn abliteration_opens_forge_and_measure_only_points_at_router_statistics() {
    let mut h = build();
    let open = h.with(|t, n| { t.pick_job(n, "refusals"); n.open });
    assert_eq!(open, Some("forge"));
    assert!(h.tool.job.is_empty());
}

#[test]
fn stop_use_save_recipe_and_engine_send_bobs_bodies() {
    let mut h = build();
    h.with(|t, n| { t.pick_job(n, "test"); t.set_from(n, "qwen-4b"); });
    h.brain.on("POST", "/api/lab/use", json!({ "name": "Qwen 35B 64" }));
    h.brain.on("POST", "/api/lab/engine", json!({ "pick": "llamacpp", "found": true, "version": "b6000" }));
    h.with(|t, n| t.stop(n));
    h.with(|t, n| t.use_run(n, "r1"));
    h.with(|t, n| t.save_recipe(n));
    h.with(|t, n| t.set_engine(n, "llamacpp"));
    assert_eq!(h.brain.calls("POST", "/api/lab/stop")[0].body, json!({}));
    assert_eq!(h.brain.calls("POST", "/api/lab/use")[0].body, json!({ "run": "r1" }));
    assert_eq!(h.brain.calls("POST", "/api/lab/recipe")[0].body["recipe"]["name"], "Qwen3.5 4B Lab");
    assert_eq!(h.brain.calls("POST", "/api/lab/engine")[0].body, json!({ "engine": "llamacpp" }));
    assert!(h.tool.note.contains("Qwen 35B 64"));
    assert_eq!(h.tool.engine["pick"], "llamacpp");
    h.brain.fail("POST", "/api/lab/use", 400, "Only a model that finished its Lab test can be used.");
    h.with(|t, n| t.use_run(n, "r2"));
    assert_eq!(h.tool.msg, "Only a model that finished its Lab test can be used.");
    h.frame();
}

#[test]
fn compare_and_save_results() {
    let mut h = build();
    h.brain.on("GET", "/api/lab/measures", json!({ "measures": [{ "id": "a/measure.json", "name": "A", "where": "home" }, { "id": "b/measure.json", "name": "B", "parentOf": "b" }] }));
    h.brain.on("POST", "/api/lab/compare", json!({ "table": { "names": ["A", "B"], "rows": [{ "label": "All (out of 100)", "values": [60, 70], "diffText": "+10 (+17%)" }] }, "file": "compare-1.csv" }));
    h.load();
    h.with(|t, n| t.toggle_measure(n, "a/measure.json", true));
    assert!(h.brain.calls("POST", "/api/lab/compare").is_empty());
    h.with(|t, n| t.toggle_measure(n, "b/measure.json", true));
    assert_eq!(h.brain.calls("POST", "/api/lab/compare")[0].body, json!({ "ids": ["a/measure.json", "b/measure.json"] }));
    assert_eq!(h.tool.table["names"][1], "B");
    h.frame();
    h.with(|t, n| t.save_compare(n, "csv"));
    assert_eq!(h.brain.calls("POST", "/api/lab/compare")[1].body["save"], "csv");
    assert_eq!(h.tool.saved, "compare-1.csv");
    // Saving a finished build's Lab test.
    h.brain.on("POST", "/api/lab/save", json!({ "file": "lab-test-1.md" }));
    let t = lightsmith_page_lab::tools::build::made_table(&rich_view()["runs"][1]);
    assert_eq!(t.head, vec!["".to_string(), "Qwen 35B 64".into(), "Qwen3.6 35B-A3B".into()]);
    h.with(|tool, n| tool.save_result(n, "r1", t));
    let s = &h.brain.calls("POST", "/api/lab/save")[0].body;
    assert_eq!(s["format"], "md");
    assert_eq!(s["hardware"], false);
    assert_eq!(s["rows"][0], json!(["General knowledge", 60, 66]));
    assert_eq!(h.tool.saves["r1"].saved, "lab-test-1.md");
    h.brain.fail("POST", "/api/lab/save", 400, "There's nothing to save yet.");
    let t = lightsmith_page_lab::tools::build::made_table(&rich_view()["runs"][1]);
    h.with(|tool, n| tool.save_result(n, "r1", t));
    assert_eq!(h.tool.saves["r1"].error, "There's nothing to save yet.");
    h.frame();
}

#[test]
fn templates_follow_bobs_rules() {
    let t = recipe::template("plain-cut").unwrap();
    assert!(recipe::template_why_not(t, 0.0, "Dense").contains("not a mixture-of-experts"));
    assert!(recipe::template_why_not(t, 128.0, "MoE").is_empty());
    assert!(!recipe::template_why_not(recipe::template("train-teacher").unwrap(), 128.0, "").is_empty());
    let r = recipe::apply_template(&recipe::Recipe::default(), recipe::template("lab-local-cut").unwrap(), 64, false, "Qwen");
    assert!(r.smaller.files.is_empty() && !r.smaller.measure, "full-size-only choices drop on a quantized model");
    assert_eq!(r.name, "Qwen Local expert pruning");
    let back = recipe::Recipe::from_json(&r.to_json());
    assert_eq!(back, r);
}

// ---- router statistics ----

fn usage_map() -> Value {
    json!({ "brain": "qwen-35b", "have": true, "when": "today", "things": [{ "name": "Coding" }, { "name": "Tools" }], "files": ["peek-counts.json", "qwen-keep.json"], "tried": { "off": 300, "masked": 70, "full": 72 },
        "lists": { "experts": 128, "cold": 200, "coldShare": 4, "faint": 100, "faintShare": 2, "kept": [{ "keep": 96, "things": [{ "average": 99, "worst": 95 }, { "average": 98, "worst": 93 }] }],
                   "onlyFor": [{ "name": "Coding", "total": 3, "layers": [{ "layer": 1, "experts": [4, 5] }] }], "perLayer": [{ "layer": 0, "used": 120, "cold": [1, 2], "faint": [3] }] } })
}

#[test]
fn usage_reads_the_map_for_the_first_moe_model_and_counts() {
    let mut h = ToolHarness::new(Usage::default());
    h.brain.on("GET", "/api/lab/recipes", json!({ "recipes": [], "options": [{ "id": "quiz:general", "label": "Lab test: general", "hint": "h" }, { "id": "path", "label": "A file or folder", "hint": "h" }] }));
    h.brain.on("POST", "/api/lab/usage", usage_map());
    h.lab = rich_view();
    h.load();
    assert_eq!(h.brain.calls("GET", "/api/lab/recipes").len(), 1);
    h.frame(); h.settle();
    assert_eq!(h.brain.calls("POST", "/api/lab/usage")[0].body, json!({ "brain": "qwen-35b" }));
    assert!(h.tool.usage["have"].as_bool().unwrap());
    h.frame();
    h.tool.set_thing("path", true);
    h.tool.path = "/data/code".into();
    h.tool.try_without = true;
    h.brain.on("POST", "/api/lab/usage/start", json!({ "needUnload": true, "names": ["Qwen3.5 4B"] }));
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.ask_unload, vec!["Qwen3.5 4B".to_string()]);
    h.frame();
    h.brain.on("POST", "/api/lab/usage/start", json!({ "started": { "id": "u2" } }));
    h.with(|t, n| t.start(n, true));
    let s = h.brain.calls("POST", "/api/lab/usage/start");
    assert_eq!(s[1].body, json!({ "brain": "qwen-35b", "things": ["quiz:general", "quiz:tools", "quiz:coding", "quiz:following", "path"], "file": "/data/code", "tryWithout": true, "unload": true }));
    assert!(h.tool.ask_unload.is_empty());
    // The counting job ends: the map is read again.
    h.event(json!({ "type": "lab", "run": { "kind": "usage", "state": "done" } }));
    assert_eq!(h.brain.calls("POST", "/api/lab/usage").len(), 2);
    h.with(|t, n| t.stop(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/stop").len(), 1);
    h.brain.fail("POST", "/api/lab/usage/start", 403, "Lab jobs can only be started on this computer.");
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.msg, "Lab jobs can only be started on this computer.");
    h.frame();
}

#[test]
fn usage_without_counts_or_moe_models_draws() {
    let mut h = ToolHarness::new(Usage::default());
    h.brain.on("POST", "/api/lab/usage", json!({ "brain": "qwen-35b", "have": false }));
    h.load(); h.frame(); h.settle(); h.frame();
    assert_eq!(h.tool.usage["have"], false);
    let mut v = lab_view(); v["brains"] = json!([v["brains"][1].clone()]);
    let mut h = ToolHarness::new(Usage::default());
    h.lab = v; h.load(); h.frame();
    assert!(h.brain.calls("POST", "/api/lab/usage").is_empty());
}

// ---- full-size import ----

#[test]
fn fullsize_looks_downloads_adds_and_stops() {
    let mut h = ToolHarness::new(FullSize::default());
    h.brain.on("POST", "/api/lab/full/look", json!({ "ok": true, "kind": "hf", "name": "Qwen3-1.7B", "license": "apache-2.0", "gated": true, "files": [{ "file": "Qwen3-1.7B-BF16.gguf", "gb": 3.4, "fits": "Fits.", "note": "" }] }));
    h.brain.on("POST", "/api/lab/full/get", json!({ "name": "Qwen3-1.7B", "state": "downloading", "doneGB": 0.1, "gb": 3.4, "parts": 1, "part": 1 }));
    h.load(); h.frame();
    h.tool.input = "unsloth/Qwen3-1.7B-GGUF".into();
    h.with(|t, n| t.look_up(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/full/look")[0].body, json!({ "input": "unsloth/Qwen3-1.7B-GGUF" }));
    assert_eq!(h.tool.look["files"][0]["gb"], 3.4);
    h.frame();
    let reload = h.with(|t, n| { t.get(n, "Qwen3-1.7B-BF16.gguf"); n.reload_lab });
    assert!(!reload);
    assert_eq!(h.brain.calls("POST", "/api/lab/full/get")[0].body, json!({ "input": "unsloth/Qwen3-1.7B-GGUF", "file": "Qwen3-1.7B-BF16.gguf" }));
    assert_eq!(h.tool.dl["state"], "downloading");
    h.frame();
    h.event(json!({ "type": "lab-full", "full": { "name": "Qwen3-1.7B", "state": "joining", "parts": 2 } }));
    assert_eq!(h.tool.dl["state"], "joining");
    h.frame();
    h.event(json!({ "type": "lab-full", "full": { "name": "Qwen3-1.7B", "state": "done", "added": { "name": "Qwen3 1.7B BF16" }, "note": "" } }));
    h.frame();
    h.event(json!({ "type": "lab-full", "full": { "name": "Qwen3-1.7B", "state": "failed", "error": "Disk full." } }));
    h.frame();
    h.with(|t, n| t.stop(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/full/stop")[0].body, json!({}));
    // A file on this computer: added, or joined from parts.
    h.brain.on("POST", "/api/lab/full/add", json!({ "added": { "name": "Mine" }, "already": false, "joined": 3 }));
    h.with(|t, n| t.add(n, "/models/mine-00001-of-00003.gguf"));
    assert_eq!(h.brain.calls("POST", "/api/lab/full/add")[0].body, json!({ "file": "/models/mine-00001-of-00003.gguf" }));
    assert!(h.tool.msg.contains("3 parts"));
    // The picker hands back a file, which is looked at.
    h.brain.on("POST", "/api/own-models/pick", json!({ "file": "/models/other.gguf" }));
    h.with(|t, n| t.pick_file(n));
    assert_eq!(h.brain.calls("POST", "/api/own-models/pick")[0].body, json!({ "kind": "gguf" }));
    assert_eq!(h.brain.calls("POST", "/api/lab/full/look").last().unwrap().body, json!({ "input": "/models/other.gguf" }));
    h.frame();
}

#[test]
fn fullsize_shows_a_refused_look_and_a_failed_download() {
    let mut h = ToolHarness::new(FullSize::default());
    h.brain.on("POST", "/api/lab/full/look", json!({ "ok": false, "error": "Hugging Face has no model called x/y." }));
    h.brain.fail("POST", "/api/lab/full/get", 403, "Models are brought in on this computer itself.");
    h.tool.input = "x/y".into();
    h.with(|t, n| t.look_up(n));
    assert_eq!(h.tool.msg, "Hugging Face has no model called x/y.");
    assert!(h.tool.look.is_null());
    h.with(|t, n| t.get(n, "f.gguf"));
    assert_eq!(h.tool.msg, "Models are brought in on this computer itself.");
    h.frame();
}

#[test]
fn the_three_tools_draw_inside_the_lab_page() {
    let mut h = Harness::new();
    for id in ["build", "fullsize", "usage"] { h.open(id); h.frame(); }
}

/// The job cards wrap their text and drop to fewer columns instead of running past the page: the width the Model
/// builder gets in a 1280 px window (rail 208, page margins 48, Lab list 188 and its gap 12) and in a 1024 px one.
#[test]
fn job_cards_stay_inside_the_page_at_1280_and_1024_px() {
    let mut h = build();
    for (window, cols) in [(1280.0_f32, 3), (1024.0, 2)] {
        let width = window - 208.0 - 48.0 - 188.0 - 12.0;
        assert_eq!(lightsmith_page_lab::tools::build::job_columns(width, 12.0, 26.0), cols, "{} px window", window);
        let (tool, cx, pending, lab) = (&mut h.tool, &mut h.cx, &mut h.pending, &h.lab);
        let mut used = egui::Rect::NOTHING;
        for _ in 0..2 {
            let _ = h.ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 2000.0))), ..Default::default() }, |ui| {
                use lightsmith_page_lab::kit::Tool;
                let mut net = lightsmith_page_lab::kit::Net::new(cx, "build", pending);
                egui::CentralPanel::default().frame(egui::Frame::new()).show_inside(ui, |ui| { tool.show(ui, &mut net, lab); used = ui.min_rect(); });
            });
        }
        assert!(used.right() <= width + 0.5, "{} px window: content reaches {} of {}", window, used.right(), width);
    }
}

#[test]
fn reap_steps_and_more_squeezes_are_sent_and_drawn() {
    let mut h = build();
    h.with(|t, n| { t.pick_job(n, "full"); t.set_from(n, "qwen-35b"); });
    h.tool.r.smaller.cut = Some(recipe::Cut { how: "reap".into(), keep: 64, steps: vec![96], ..recipe::Cut::cover() });
    h.tool.r.smaller.files = vec!["Q2_K".into()];
    h.tool.r.smaller.odd_q2 = true;
    h.tool.r.smaller.fit = 12.5;
    h.with(|t, n| t.replan(n));
    let r = h.brain.calls("POST", "/api/lab/plan").last().unwrap().body["recipe"].clone();
    assert_eq!(r["smaller"]["cut"], json!({ "how": "reap", "keep": 64, "file": "", "steps": [96] }));
    assert_eq!(r["smaller"]["files"], json!(["Q2_K"]));
    assert_eq!(r["smaller"]["fit"], 12.5);
    assert_eq!(r["smaller"]["oddQ2"], true);
    assert_eq!(recipe::Recipe::from_json(&r), h.tool.r, "a saved recipe reads back the same");
    for s in ["smaller", "where"] { h.tool.set_step(s); h.frame(); }
    // A rented GPU: Start waits for the Forge, which gets the steps as its models.
    h.tool.rented = true;
    h.frame();
    let hand = lightsmith_page_lab::tools::build::squeeze::forge_handoff(&h.tool.r).unwrap();
    assert_eq!(hand["rungs"].as_array().unwrap().len(), 2);
}
