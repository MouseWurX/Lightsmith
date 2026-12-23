//! Datasets, Fine-tuning and Best-of-N answers against the fake brain: the routes each loads, the bodies each action
//! sends, and good and failed answers drawn without a panic.
mod support;
use lightsmith_page_lab::tools::{best::Best, datasets::Datasets, finetune::Finetune};
use serde_json::{json, Value};
use support::*;

fn body(h: &FakeBrain, method: &str, path: &str) -> Value {
    let c = h.calls(method, path);
    assert!(!c.is_empty(), "no {method} {path}");
    c.last().unwrap().body.clone()
}

fn lab_with_sets() -> Value {
    let mut v = lab_view();
    v["lessonSkills"] = json!([{ "id": "tools", "label": "Tools", "hint": "Tool calls" }, { "id": "coding", "label": "Coding", "hint": "" }]);
    v["lessonKinds"] = json!([{ "id": "material", "label": "Working with my material", "hint": "Q and A" }, { "id": "chats", "label": "My past conversations", "hint": "" }]);
    v["lessonSets"] = json!([{ "id": "notes", "name": "Lessons from notes", "count": 40, "skills": ["Notes"], "teacher": "Qwen3.6 35B-A3B", "done": true, "built": true, "kinds": ["material"] },
                             { "id": "hf-set", "name": "Open set", "count": 900, "skills": [], "teacher": "", "done": true, "built": false, "added": true, "source": "owner/set", "license": "" }]);
    v["runs"] = json!([{ "id": "w1", "kind": "write", "name": "Lessons", "from": "Qwen3.6 35B-A3B", "state": "running", "stepLabel": "Write 500 lessons: 20 written", "progress": 4, "notes": [] },
                       { "id": "b1", "kind": "build", "name": "Notes", "from": "Qwen3.6 35B-A3B", "state": "done", "report": { "lessons": 40, "minutes": 12, "held": 2 }, "notes": [] }]);
    v["sampleCount"] = json!(12); v["buildMax"] = json!(5000); v["secondsPerLesson"] = json!(25);
    v
}

fn card(key: &str) -> Value { json!({ "key": key, "skill": "Notes", "kind": "material", "think": true, "source": { "name": "a.md", "at": 3 }, "user": "What does it say?", "read": "The passage.", "answer": "It says so.", "thinking": "Hmm" }) }

// ---- Datasets ----

#[test]
fn datasets_draws_with_the_lab_view_and_without_it() {
    let mut h = ToolHarness::new(Datasets::default());
    h.lab = lab_with_sets();
    h.load(); h.frame();
    h.lab = Value::Null; h.frame();
}

#[test]
fn synthetic_data_plans_and_starts_with_bobs_body() {
    let mut h = ToolHarness::new(Datasets::default());
    h.lab = lab_with_sets();
    h.brain.on("POST", "/api/lab/write/plan", json!({ "problems": [], "notes": ["A teacher teaches best when it is good."], "hours": 3, "file": "x" }));
    h.with(|t, n| t.open_write(n));
    assert_eq!(body(&h.brain, "POST", "/api/lab/write/plan")["write"], json!({ "name": "", "teacher": "", "skills": ["tools", "coding", "chat"], "count": 500, "think": "half" }));
    let lab = h.lab.clone();
    h.with(|t, n| t.set_write_teacher(n, &lab, "qwen-35b"));
    assert_eq!(body(&h.brain, "POST", "/api/lab/write/plan")["write"]["name"], "Lessons from Qwen3.6 35B-A3B");
    h.frame();
    // A model on the card: the offer, then unload and start.
    h.brain.on("POST", "/api/lab/write", json!({ "needUnload": true, "names": ["Qwen3.5 4B"] }));
    h.with(|t, n| t.start_write(n, false));
    assert_eq!(h.tool.ask_unload, vec!["Qwen3.5 4B".to_string()]);
    assert_eq!(h.tool.unload_for, "write");
    h.frame();
    h.brain.on("POST", "/api/lab/write", json!({ "started": { "id": "w2" } }));
    h.with(|t, n| t.start_write(n, true));
    let b = body(&h.brain, "POST", "/api/lab/write");
    assert_eq!(b["unload"], true);
    assert_eq!(b["write"]["teacher"], "qwen-35b");
    assert!(!h.tool.writing && h.tool.ask_unload.is_empty());
    h.frame();
}

#[test]
fn a_refused_plan_and_a_failed_start_show_their_reasons() {
    let mut h = ToolHarness::new(Datasets::default());
    h.lab = lab_with_sets();
    h.brain.fail("POST", "/api/lab/write/plan", 400, "Give the lesson set a name.");
    h.brain.fail("POST", "/api/lab/write", 403, "Lab jobs can only be started on this computer.");
    h.with(|t, n| t.open_write(n));
    assert_eq!(h.tool.wplan["problems"][0], "Give the lesson set a name.");
    h.with(|t, n| t.start_write(n, false));
    assert!(h.tool.msg.contains("only be started"));
    assert!(h.tool.writing, "a failed start keeps the form open");
    h.frame();
}

#[test]
fn dataset_building_adds_sources_surveys_samples_and_builds() {
    let mut h = ToolHarness::new(Datasets::default());
    h.lab = lab_with_sets();
    h.brain.on("POST", "/api/lab/build/plan", json!({ "problems": [], "notes": [], "hours": 2, "skills": ["Notes"], "sample": [card("k1"), card("k2")], "file": "x" }));
    h.brain.on("POST", "/api/lab/build/survey", json!({ "files": 3, "byKind": { "document": 3 }, "words": 12000, "passages": 30, "exchanges": 0, "skipped": [{ "name": "b.xls", "why": "a spreadsheet" }],
        "dupes": 1, "notProse": 1, "held": [{ "name": "c.md", "at": 2, "why": "an e-mail", "peek": "mail" }], "otherPeople": true, "supply": { "material": 120 }, "perSkill": { "Notes": { "passages": 30, "exchanges": 0 } },
        "samples": [{ "name": "a.md", "at": 1, "text": "Some text" }], "wouldLearn": "How you work.", "supplyTotal": 120 }));
    h.with(|t, n| t.open_build(n));
    h.tool.add_item("/home/x/my_notes.md");
    h.tool.add_item("/home/x/my_notes.md");
    assert_eq!(h.tool.bld.items.len(), 1, "no duplicates");
    assert_eq!(h.tool.bld.items[0].skill, "My notes");
    assert_eq!(h.tool.bld.name, "Lessons from my notes");
    h.tool.typed_path = "/srv/Chats/".into();
    h.with(|t, n| t.add_typed(n));
    assert_eq!(h.tool.bld.items[1].skill, "Chats");
    h.with(|t, n| t.survey(n));
    let b = body(&h.brain, "POST", "/api/lab/build/survey")["build"].clone();
    assert_eq!(b["items"], json!([{ "path": "/home/x/my_notes.md", "skill": "My notes" }, { "path": "/srv/Chats/", "skill": "Chats" }]));
    assert_eq!(b["kinds"], json!(["material"]));
    assert_eq!(b["feedback"], json!({ "dropFiles": [], "notKinds": {}, "badIdeas": [] }));
    assert_eq!(h.tool.bsurvey["supplyTotal"], 120);
    h.frame();
    // Not like this: the feedback goes into the next plan.
    h.with(|t, n| t.feedback(n, "kind", "k1", "a.md", "material"));
    h.with(|t, n| t.feedback(n, "file", "k2", "a.md", ""));
    h.with(|t, n| t.feedback(n, "idea", "k2", "", ""));
    let fb = body(&h.brain, "POST", "/api/lab/build/plan")["build"]["feedback"].clone();
    assert_eq!(fb, json!({ "dropFiles": ["a.md"], "notKinds": { "a.md": ["material"] }, "badIdeas": ["k2"] }));
    assert!(h.tool.bsurvey.is_null(), "feedback asks for a new survey, like Bob");
    h.with(|t, n| t.start_sample(n, false));
    assert_eq!(body(&h.brain, "POST", "/api/lab/build/sample")["unload"], false);
    assert!(h.tool.building, "a sample keeps the form open");
    h.with(|t, n| t.start_build(n, false));
    assert_eq!(body(&h.brain, "POST", "/api/lab/build")["build"]["count"], 300);
    assert!(!h.tool.building);
    h.frame();
}

#[test]
fn picking_a_folder_uses_the_brains_dialog() {
    let mut h = ToolHarness::new(Datasets::default());
    h.lab = lab_with_sets();
    h.brain.on("POST", "/api/pick-folder", json!({ "folder": "/home/x/Writing" }));
    h.brain.on("POST", "/api/own-models/pick", json!({ "error": "No file picked." }));
    h.with(|t, n| t.open_build(n));
    h.with(|t, n| t.pick_item(n, true));
    assert_eq!(body(&h.brain, "POST", "/api/pick-folder"), json!({ "purpose": "project" }));
    assert_eq!(h.tool.bld.items[0].path, "/home/x/Writing");
    h.with(|t, n| t.pick_item(n, false));
    assert_eq!(body(&h.brain, "POST", "/api/own-models/pick"), json!({ "kind": "docs" }));
    assert_eq!(h.tool.msg, "No file picked.");
}

#[test]
fn a_finished_sample_run_replans_the_build() {
    let mut h = ToolHarness::new(Datasets::default());
    h.lab = lab_with_sets();
    h.with(|t, n| t.open_build(n));
    h.brain.clear();
    h.event(json!({ "type": "lab", "run": { "id": "s1", "kind": "sample", "state": "done" } }));
    assert_eq!(h.brain.calls("POST", "/api/lab/build/plan").len(), 1);
    h.event(json!({ "type": "lab", "run": { "id": "s1", "kind": "sample", "state": "running" } }));
    assert_eq!(h.brain.calls("POST", "/api/lab/build/plan").len(), 1);
}

#[test]
fn the_viewer_searches_pages_removes_and_exports() {
    let mut h = ToolHarness::new(Datasets::default());
    h.lab = lab_with_sets();
    h.brain.on("POST", "/api/lab/set", json!({ "id": "notes", "name": "Lessons from notes", "total": 40, "found": 40, "from": 0, "files": ["a.md", "b.md"], "skills": ["Notes"], "kinds": ["material"], "cards": [card("k1")], "sources": { "held": 2, "dupes": 1 } }));
    h.with(|t, n| t.open_set(n, "notes"));
    assert_eq!(body(&h.brain, "POST", "/api/lab/set"), json!({ "id": "notes", "q": "", "skill": "", "file": "", "kind": "", "from": 0 }));
    h.frame();
    h.with(|t, n| t.load_viewer(n, "notes", true));
    assert_eq!(body(&h.brain, "POST", "/api/lab/set")["from"], 1);
    assert_eq!(h.tool.viewer["cards"].as_array().unwrap().len(), 2, "Show more appends");
    h.brain.on("POST", "/api/lab/set/remove", json!({ "removed": 1, "total": 39 }));
    h.with(|t, n| t.remove_lesson(n, "k1"));
    assert_eq!(body(&h.brain, "POST", "/api/lab/set/remove"), json!({ "id": "notes", "keys": ["k1"] }));
    h.with(|t, n| t.remove_file(n, "a.md"));
    assert_eq!(body(&h.brain, "POST", "/api/lab/set/remove"), json!({ "id": "notes", "file": "a.md" }));
    // Export: the check, then the zip.
    h.brain.on("POST", "/api/lab/set/export", json!({ "lessons": 40, "changes": [{ "what": "names", "n": 3 }] }));
    h.with(|t, n| t.export_check(n, "notes"));
    assert_eq!(body(&h.brain, "POST", "/api/lab/set/export"), json!({ "id": "notes", "check": true }));
    assert_eq!(h.tool.export_info["id"], "notes");
    h.frame();
    h.brain.on("POST", "/api/lab/set/export", json!({ "file": "/tmp/out/notes-lessons.zip", "lessons": 40, "changes": [] }));
    h.with(|t, n| t.export_to(n, "/tmp/out"));
    assert_eq!(body(&h.brain, "POST", "/api/lab/set/export"), json!({ "id": "notes", "folder": "/tmp/out" }));
    assert_eq!(h.tool.export_info["file"], "/tmp/out/notes-lessons.zip");
    h.frame();
    h.with(|t, n| t.open_set(n, "notes"));
    assert!(h.tool.viewer.is_null(), "pressing Close on the open set closes it");
}

#[test]
fn adding_a_dataset_and_stopping_a_job() {
    let mut h = ToolHarness::new(Datasets::default());
    h.lab = lab_with_sets();
    h.brain.on("POST", "/api/lab/library/add", json!({ "id": "set", "name": "Set", "count": 10, "skipped": 2, "license": "" }));
    h.tool.lib_from = "owner/set:train.jsonl".into();
    h.with(|t, n| t.add_library(n));
    assert_eq!(body(&h.brain, "POST", "/api/lab/library/add"), json!({ "from": "owner/set:train.jsonl", "name": "" }));
    assert!(h.tool.lib_msg.starts_with("Added Set: 10 examples (2 rows"));
    assert!(h.tool.lib_from.is_empty());
    h.brain.fail("POST", "/api/lab/library/add", 400, "That isn't a full path or a Hugging Face set.");
    h.tool.lib_from = "nope".into();
    h.with(|t, n| t.add_library(n));
    assert_eq!(h.tool.lib_msg, "That isn't a full path or a Hugging Face set.");
    h.with(|t, n| t.stop(n));
    assert_eq!(body(&h.brain, "POST", "/api/lab/stop"), json!({}));
    h.frame();
}

// ---- Fine-tuning ----

fn teach_view() -> Value {
    json!({ "mistakes": 3, "teachers": [{ "id": "qwen-35b", "name": "Qwen3.6 35B-A3B" }], "trainer": { "ok": false, "supported": true, "sizeGB": 9, "version": "", "licences": [["PyTorch", "BSD"]], "uv": "0.5", "python": "3.12", "llamacpp": "b5000" },
        "fit": [{ "gb": 16, "dense": 14, "moe": 30 }], "squeezeTypes": ["Q5_K_M", "Q4_K_M"], "brains": [{ "id": "qwen-4b", "name": "Qwen3.5 4B" }], "sets": [{ "id": "notes", "name": "Notes", "count": 40 }],
        "runs": [{ "id": "t1", "kind": "teach", "name": "Qwen tuned", "from": "Qwen3.5 4B", "state": "done", "used": false,
            "report": { "made": { "score": 71 }, "from": { "score": 65 }, "learned": 40, "skipped": 1, "sizeGB": 2.5, "squeeze": { "type": "Q4_K_M", "surprise": { "full": 8.1, "plain": 8.9, "aware": 8.4 } } } },
                 { "id": "t2", "kind": "teach", "name": "Broken", "from": "Qwen3.5 4B", "state": "failed", "error": "Out of memory." }] })
}

#[test]
fn finetune_loads_its_view_and_draws() {
    let mut h = ToolHarness::new(Finetune::default());
    h.brain.on("GET", "/api/lab/teach", teach_view());
    h.load();
    assert_eq!(h.brain.calls("GET", "/api/lab/teach").len(), 1);
    assert_eq!(h.tool.view["mistakes"], 3);
    h.frame();
    h.tool.view["trainer"]["ok"] = json!(true); h.tool.confirm_remove = true; h.frame();
    h.tool.view["trainer"]["supported"] = json!(false); h.frame();
}

#[test]
fn finetune_failed_load_shows_the_error() {
    let mut h = ToolHarness::new(Finetune::default());
    h.brain.fail("GET", "/api/lab/teach", 403, "The Lab is off.");
    h.load(); h.frame();
    assert_eq!(h.tool.msg, "The Lab is off.");
}

#[test]
fn finetune_plans_starts_and_saves_with_bobs_body() {
    let mut h = ToolHarness::new(Finetune::default());
    h.brain.on("GET", "/api/lab/teach", teach_view());
    h.brain.on("POST", "/api/lab/teach/plan", json!({ "where": "here", "fit": { "why": "It fits." }, "hours": 0.5, "disk": { "work": 20, "keep": 3 }, "lessons": { "name": "Notes", "count": 40 }, "problems": [], "notes": ["n"] }));
    h.load();
    h.tool.name = "Tuned".into(); h.tool.brain_id = "qwen-4b".into(); h.tool.set_id = "notes".into();
    h.with(|t, n| t.replan(n));
    assert_eq!(body(&h.brain, "POST", "/api/lab/teach/plan"), json!({ "name": "Tuned", "epochs": 1, "where": "", "way": "lessons", "brain": { "kind": "lab", "id": "qwen-4b" }, "lessons": { "kind": "set", "id": "notes" } }));
    h.frame();
    h.tool.way = "squeeze".into(); h.tool.rented = true;
    h.with(|t, n| t.replan(n));
    let b = body(&h.brain, "POST", "/api/lab/teach/plan");
    assert_eq!((b["where"].clone(), b["squeeze"].clone()), (json!("rented"), json!("Q4_K_M")));
    h.brain.on("POST", "/api/lab/teach/start", json!({ "needUnload": true, "names": ["Qwen3.6 35B-A3B"] }));
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.ask_unload, vec!["Qwen3.6 35B-A3B".to_string()]);
    h.frame();
    h.brain.on("POST", "/api/lab/teach/start", json!({ "started": {} }));
    h.with(|t, n| t.start(n, true));
    assert_eq!(body(&h.brain, "POST", "/api/lab/teach/start")["unload"], true);
    assert!(h.tool.ask_unload.is_empty());
    h.brain.on("POST", "/api/lab/teach/rented", json!({ "file": "tuned.json", "line": "Saved as the Forge plan \"tuned\"." }));
    h.with(|t, n| t.save_rented(n));
    assert_eq!(h.tool.done, "Saved as the Forge plan \"tuned\".");
    h.frame();
}

#[test]
fn finetune_sources_look_up_on_hugging_face() {
    let mut h = ToolHarness::new(Finetune::default());
    h.brain.on("GET", "/api/lab/teach", teach_view());
    h.brain.on("POST", "/api/lab/forge/hf", json!({ "ok": true, "repo": "Qwen/Qwen3-4B", "revision": "", "license": "apache-2.0", "licenseOpen": true, "kind": "model", "moe": false, "paramsB": 4, "cls": "small", "url": "https://huggingface.co/Qwen/Qwen3-4B" }));
    h.load();
    h.tool.brain_pick = "source".into(); h.tool.brain.value = "Qwen/Qwen3-4B".into();
    h.with(|t, n| t.look(n, "brain"));
    assert_eq!(body(&h.brain, "POST", "/api/lab/forge/hf"), json!({ "ref": "Qwen/Qwen3-4B", "kind": "model" }));
    let b = body(&h.brain, "POST", "/api/lab/teach/plan");
    assert_eq!(b["brain"], json!({ "kind": "hf", "repo": "Qwen/Qwen3-4B", "revision": "", "file": "", "license": "apache-2.0", "moe": false }));
    h.frame();
    // An unchecked repo and a local file go as Bob sends them.
    h.tool.lessons_pick = "source".into(); h.tool.lessons.value = "owner/data".into();
    assert_eq!(h.tool.body()["lessons"], json!({ "kind": "hf", "ref": "owner/data", "unchecked": true }));
    h.tool.lessons.kind = "local".into(); h.tool.lessons.value = " /data/set.jsonl ".into();
    assert_eq!(h.tool.body()["lessons"], json!({ "kind": "local", "value": "/data/set.jsonl" }));
    h.brain.fail("POST", "/api/lab/forge/hf", 400, "Hugging Face couldn't find that.");
    h.tool.lessons.kind = "hf".into();
    h.with(|t, n| t.look(n, "lessons"));
    assert_eq!(h.tool.lessons.info["error"], "Hugging Face couldn't find that.");
    h.frame();
}

#[test]
fn finetune_trainer_use_and_mistakes() {
    let mut h = ToolHarness::new(Finetune::default());
    h.brain.on("GET", "/api/lab/teach", teach_view());
    h.load();
    h.brain.clear();
    h.with(|t, n| t.get_trainer(n));
    assert_eq!(body(&h.brain, "POST", "/api/lab/teach/trainer"), json!({}));
    assert_eq!(h.brain.calls("GET", "/api/lab/teach").len(), 1, "reads its view again");
    h.tool.confirm_remove = true;
    h.with(|t, n| t.remove_trainer(n));
    assert_eq!(body(&h.brain, "POST", "/api/lab/teach/trainer/remove"), json!({}));
    assert!(!h.tool.confirm_remove);
    h.with(|t, n| t.use_run(n, "t1"));
    assert_eq!(body(&h.brain, "POST", "/api/lab/teach/use"), json!({ "id": "t1" }));
    assert!(h.tool.done.contains("model list"));
    h.brain.on("POST", "/api/lab/mistakes", json!({ "needUnload": true, "names": ["Big"] }));
    h.tool.m_teacher = "qwen-35b".into();
    h.with(|t, n| t.mistakes(n));
    assert_eq!(body(&h.brain, "POST", "/api/lab/mistakes"), json!({ "teacher": "qwen-35b", "unload": false }));
    assert!(h.tool.m_unload);
    h.brain.on("POST", "/api/lab/mistakes", json!({ "started": {} }));
    h.with(|t, n| t.mistakes(n));
    assert_eq!(body(&h.brain, "POST", "/api/lab/mistakes")["unload"], true);
    assert!(!h.tool.m_unload);
    h.brain.fail("POST", "/api/lab/teach/use", 400, "That isn't a brain taught here.");
    h.with(|t, n| t.use_run(n, "zz"));
    assert_eq!(h.tool.msg, "That isn't a brain taught here.");
    h.frame();
}

#[test]
fn finetune_reloads_when_its_run_ends() {
    let mut h = ToolHarness::new(Finetune::default());
    h.brain.on("GET", "/api/lab/teach", teach_view());
    h.load();
    h.brain.clear();
    h.event(json!({ "type": "lab", "run": { "kind": "trainer", "state": "done" } }));
    h.event(json!({ "type": "lab", "run": { "kind": "make", "state": "done" } }));
    assert_eq!(h.brain.calls("GET", "/api/lab/teach").len(), 1);
}

// ---- Best-of-N answers ----

fn best_view() -> Value {
    json!({ "trainer": { "ok": false, "supported": true, "sizeGB": 9 }, "brains": [{ "id": "small", "name": "Small", "family": "qwen", "paramsB": 4 }, { "id": "big", "name": "Big", "family": "qwen", "paramsB": 35 }],
        "sets": [{ "id": "notes", "name": "Notes", "count": 40 }], "answers": [2, 4, 8], "answersDefault": 4, "limits": [50, 100, 200], "limitDefault": 200, "good": 6, "gap": 2,
        "runs": [{ "id": "b1", "kind": "best", "name": "Small best", "from": "Small", "state": "done", "used": false,
            "report": { "saw": "It got better.", "judgeName": "Big", "held": 10, "before": { "judge": 55 }, "after": { "judge": 68 }, "made": { "score": 70 }, "from": { "score": 64 }, "asked": 190, "taughtBest": 150, "rescued": 5, "pairs": 80, "checked": 12, "unreadable": 1,
                "parts": { "modules": 24, "fellBack": 2 }, "sizeGB": 2.5, "examples": [{ "question": "Q?", "best": "A", "bestScore": 9, "worst": "B", "worstScore": 2 }], "line": "" } }] })
}

#[test]
fn best_loads_plans_and_starts_with_bobs_body() {
    let mut h = ToolHarness::new(Best::default());
    h.brain.on("GET", "/api/lab/best", best_view());
    h.brain.on("POST", "/api/lab/best/parts", json!({ "recordings": [{ "id": "r1", "name": "Scan", "when": "today", "skills": [{ "id": "code", "label": "Coding" }] }], "lists": [{ "id": "l1", "label": "Coding experts", "count": 30 }] }));
    h.brain.on("POST", "/api/lab/best/plan", json!({ "where": "here", "fit": { "why": "It fits." }, "minutes": 90, "teachHours": 1.5, "disk": { "work": 12 }, "questions": { "count": 200 }, "answers": 4, "problems": [], "notes": [] }));
    h.load();
    assert_eq!(h.brain.calls("GET", "/api/lab/best").len(), 1);
    h.frame();
    h.with(|t, n| t.set_learner(n, "small"));
    assert_eq!(body(&h.brain, "POST", "/api/lab/best/parts"), json!({ "brain": "small" }));
    assert_eq!(h.brain.calls("POST", "/api/lab/best/plan").len(), 0, "no plan without a judge");
    h.tool.judge = "big".into(); h.tool.set_id = "notes".into(); h.tool.name = "Small best".into();
    h.with(|t, n| t.replan(n));
    assert_eq!(body(&h.brain, "POST", "/api/lab/best/plan"), json!({ "name": "Small best", "learner": "small", "judge": "big", "answers": 4, "limit": 200, "way": "best", "rescue": true, "key": true, "where": "",
        "questions": { "kind": "set", "id": "notes" }, "targets": { "kind": "none" } }));
    h.frame();
    h.tool.t_pick = "skill".into(); h.tool.t_rec = "r1".into(); h.tool.t_skill = "code".into(); h.tool.way = "pairs".into(); h.tool.weights_pick = "source".into();
    h.tool.weights.kind = "local".into(); h.tool.weights.value = "/models/small".into();
    h.with(|t, n| t.replan(n));
    let b = body(&h.brain, "POST", "/api/lab/best/plan");
    assert_eq!(b["targets"], json!({ "kind": "skill", "recording": "r1", "skill": "code" }));
    assert_eq!(b["weights"], json!({ "kind": "local", "value": "/models/small" }));
    h.tool.t_pick = "file".into(); h.tool.t_file = "l1".into();
    assert_eq!(h.tool.body()["targets"], json!({ "kind": "file", "id": "l1" }));
    h.frame();
    h.brain.on("POST", "/api/lab/best/start", json!({ "needUnload": true, "names": ["Big"] }));
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.ask_unload, vec!["Big".to_string()]);
    h.frame();
    h.brain.on("POST", "/api/lab/best/start", json!({ "started": {} }));
    h.with(|t, n| t.start(n, true));
    assert_eq!(body(&h.brain, "POST", "/api/lab/best/start")["unload"], true);
    h.with(|t, n| t.use_run(n, "b1"));
    assert_eq!(body(&h.brain, "POST", "/api/lab/best/use"), json!({ "id": "b1" }));
    h.frame();
}

#[test]
fn best_errors_show_and_picking_a_learner_resets_the_judge() {
    let mut h = ToolHarness::new(Best::default());
    h.brain.on("GET", "/api/lab/best", best_view());
    h.brain.fail("POST", "/api/lab/best/plan", 400, "A brain can't judge itself.");
    h.brain.fail("POST", "/api/lab/best/parts", 500, "broken");
    h.load();
    h.tool.judge = "big".into(); h.tool.t_pick = "file".into();
    h.with(|t, n| t.set_learner(n, "small"));
    assert!(h.tool.judge.is_empty() && h.tool.t_pick == "none");
    assert_eq!(h.tool.parts, json!({ "recordings": [], "lists": [] }));
    h.tool.judge = "big".into();
    h.with(|t, n| t.replan(n));
    assert_eq!(h.tool.plan["problems"][0], "A brain can't judge itself.");
    h.brain.fail("POST", "/api/lab/best/start", 403, "Only on this computer.");
    h.with(|t, n| t.start(n, false));
    assert_eq!(h.tool.msg, "Only on this computer.");
    h.frame();
    let mut h2 = ToolHarness::new(Best::default());
    h2.brain.fail("GET", "/api/lab/best", 500, "Down");
    h2.load(); h2.frame();
    assert_eq!(h2.tool.msg, "Down");
}
