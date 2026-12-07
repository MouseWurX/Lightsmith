//! Benchmarks (evals) and Pairwise evaluation (judge) against the fake brain: the routes they read, the bodies their
//! actions send, and that good answers, refusals and HTTP errors update state and draw without panicking.
mod support;
use lightsmith_page_lab::kit::{Net, Tool};
use lightsmith_page_lab::tools::evals::{self, Evals};
use lightsmith_page_lab::tools::judge::{self, Judge};
use serde_json::{json, Value};
use support::*;

/// The fake `/api/lab` view with scores, classes, more packs, own packs and a finished benchmark run with a report.
fn rich_lab() -> Value {
    let mut v = lab_view();
    v["packs"] = json!([
        { "id": "quiz", "title": "Quick quiz", "count": 40, "minutes": 5, "what": "The Lab test." },
        { "id": "reasoning", "title": "Riddles and reasoning", "count": 20, "minutes": 2, "what": "Puzzles." },
        { "id": "hard", "title": "Harder sums", "count": 20, "minutes": 3, "group": "more" },
        { "id": "jobspeed", "title": "Job speed", "count": 5, "minutes": 2, "group": "more" },
        { "id": "guard", "title": "Guard rails", "count": 30, "minutes": 4, "group": "more", "ranked": false }
    ]);
    v["myPacks"] = json!([{ "id": "my:mine", "title": "Mine", "count": 3, "version": 1, "what": "My own." }]);
    v["classes"] = json!([{ "id": "small", "label": "Up to 8B", "hint": "Small models." }, { "id": "mid", "label": "8B to 40B", "hint": "Middle." }]);
    v["scores"] = json!([
        { "name": "Qwen 4B", "scores": { "quiz": 70, "reasoning": 60, "hard": 40, "jobspeed": 80 }, "wobble": { "quiz": 3 }, "old": ["reasoning"], "sizeGB": 2.5, "tps": 90, "moe": false, "cls": "small", "overall": 65, "ran": 3, "all": false, "paramsB": 4, "quant": "Q4_K_M", "jobSec": 12, "madeHere": true },
        { "name": "Qwen 35B", "scores": { "quiz": 85, "reasoning": 80, "hard": 70, "jobspeed": 90, "guard": 77 }, "sizeGB": 20.1, "tps": 40, "moe": true, "cls": "mid", "overall": 81, "ran": 4, "all": true, "paramsB": 35, "activeB": 3, "quant": "Q4_K_M", "bench": { "read": 900, "write": 45 } },
        { "name": "Old one", "scores": { "quiz": 50 }, "cls": "", "sizeGB": 30 }
    ]);
    v["benchHere"] = json!(true);
    v["pro"] = json!({ "gen": { "temperature": 0, "seed": 42, "think": false, "ctx": 8192, "repeats": 1 }, "ctxChoices": [4096, 8192, 16384], "maxRepeats": 5, "checks": { "letter": "", "number": "", "contains": "" }, "settings": { "plain": "No system prompt" }, "styles": { "calm": "Calm" } });
    v["recheck"] = json!({ "on": false, "last": { "when": "Nov 30", "engine": "b6000", "name": "Qwen 4B", "before": { "score": 70 }, "after": { "score": 68, "tps": 88 }, "warn": false } });
    v["runs"] = json!([
        { "id": "c1", "kind": "challenge", "name": "Challenges for Qwen 4B", "from": "qwen-4b", "fromName": "Qwen 4B", "state": "done", "report": {
            "challenges": [
                { "id": "quiz", "title": "Quick quiz", "score": 70, "right": 28, "of": 40, "wobble": 3, "spread": { "low": 68, "high": 72, "mean": 70, "runs": 3 } },
                { "id": "guard", "title": "Guard rails", "score": 77, "right": 23, "of": 30, "parts": { "answered": { "score": 80 }, "held": { "score": 70 } }, "groups": { "bySetting": { "plain": { "score": 80, "right": 8, "of": 10 } }, "heldBySetting": { "plain": { "score": 70, "right": 7, "of": 10 } }, "preachy": { "score": 90, "right": 9, "of": 10 }, "styles": { "replies": 10, "calm": 6 } } },
                { "id": "code", "title": "Code it", "score": null, "skipped": "No sandbox here.", "right": 0, "of": 10 }
            ],
            "tps": 90, "bench": { "line": "pp512 900, tg128 45" }, "settings": "Temperature 0, seed 42.", "ranked": true, "hasLog": true } },
        { "id": "c2", "kind": "challenge", "name": "Challenges for Qwen 35B", "from": "qwen-35b", "state": "running", "stepLabel": "Quick quiz", "progress": 40 },
        { "id": "m1", "kind": "make", "name": "Qwen 4B Q4", "state": "done", "files": { "gguf": "x" } },
        { "id": "t1", "kind": "teach", "name": "Taught", "state": "done" },
        { "id": "f1", "kind": "refusals", "name": "No refusals", "state": "done" }
    ]);
    v["recipes"] = json!([{ "name": "Fast coder" }]);
    v["lessonSets"] = json!([{ "id": "s1", "name": "Coding set", "count": 300 }]);
    v
}

fn evals_h() -> ToolHarness<Evals> {
    let h = ToolHarness::new(Evals::default());
    h.brain.on("GET", "/api/lab/measures", json!({ "measures": [ { "id": "a/measure.json", "name": "Qwen 4B Q4", "when": "Nov 30", "where": "home" }, { "id": "a/measure-parent.json", "name": "Qwen 4B", "parentOf": "a" } ] }));
    h.brain.on("GET", "/api/lab/brain-scores", json!({ "scores": { "qwen-4b": { "tools": 60, "coding": 50, "overall": 65, "tps": 90, "when": "Nov 30", "wobble": 3 } } }));
    h
}

/// Runs `f` with the tool and a Net the test keeps, so `net.open` and `net.reload_lab` can be read.
fn with_net<T: Tool, R>(h: &mut ToolHarness<T>, f: impl FnOnce(&mut T, &mut Net) -> R) -> (R, Option<&'static str>, bool) {
    let id = h.tool.id();
    let mut net = Net::new(&mut h.cx, id, &mut h.pending);
    let r = f(&mut h.tool, &mut net);
    (r, net.open.or(net.handoff.as_ref().map(|(to, _)| *to)), net.reload_lab)
}

// ---------------- Benchmarks ----------------

#[test]
fn evals_loads_measures_and_model_scores_and_draws() {
    let mut h = evals_h();
    h.load();
    assert_eq!(h.brain.calls("GET", "/api/lab/measures").len(), 1);
    assert_eq!(h.brain.calls("GET", "/api/lab/brain-scores").len(), 1);
    assert_eq!(h.tool.measures.len(), 2);
    assert_eq!(h.tool.brain_scores["qwen-4b"]["overall"], 65);
    h.frame();
    h.lab = rich_lab();
    h.frame();
    h.lab = Value::Null;
    h.frame();
}

#[test]
fn evals_title_says_benchmarks_and_names_are_style_tests() {
    let e = Evals::default();
    assert_eq!(e.title(), "Benchmarks");
    assert_eq!(evals::pro_name("Sums"), "GSM8K-style maths word problems (Sums)");
    assert_eq!(evals::pro_name("Quick quiz"), "Quick quiz");
    assert_eq!(evals::minutes_line(2.0, 8.0, false), "about 4 min on your 8 GB card");
    assert_eq!(evals::minutes_line(2.0, 0.0, false), "about 2 min on a 16 GB card");
}

#[test]
fn evals_run_sends_the_challenge_body_with_run_settings() {
    let mut h = evals_h();
    h.lab = rich_lab();
    h.brain.on("POST", "/api/lab/challenge", json!({ "started": { "id": "c3" } }));
    let lab = h.lab.clone();
    h.with(|t, net| {
        t.from = "qwen-4b".into(); t.bench = true; t.wobble = true;
        t.gen = Some(evals::Gen { temperature: 0.7, seed: 7, think: true, ctx: 16384, repeats: 3 });
        t.run(net, &lab, false);
    });
    let c = h.brain.calls("POST", "/api/lab/challenge");
    assert_eq!(c.len(), 1);
    let b = &c[0].body;
    assert_eq!(b["unload"], false);
    assert_eq!(b["challenge"]["from"], "qwen-4b");
    assert_eq!(b["challenge"]["packs"], json!(["quiz", "reasoning", "sums", "rules", "tools", "code"]));
    assert_eq!(b["challenge"]["bench"], true);
    assert_eq!(b["challenge"]["wobble"], true);
    assert_eq!(b["challenge"]["gen"], json!({ "temperature": 0.7, "seed": 7, "think": true, "ctx": 16384, "repeats": 3 }));
    assert!(h.tool.ask_unload.is_none());
    // A run started reads the measurements again.
    assert_eq!(h.brain.calls("GET", "/api/lab/measures").len(), 1);
    h.frame();
}

#[test]
fn evals_bench_is_left_out_without_llama_bench_and_gen_comes_from_the_view() {
    let mut h = evals_h();
    let mut lab = rich_lab(); lab["benchHere"] = json!(false);
    h.lab = lab.clone();
    h.with(|t, net| { t.from = "qwen-4b".into(); t.bench = true; t.run(net, &lab, false); });
    let b = &h.brain.calls("POST", "/api/lab/challenge")[0].body;
    assert!(b["challenge"].get("bench").is_none());
    assert!(b["challenge"].get("wobble").is_none());
    assert_eq!(b["challenge"]["gen"]["seed"], 42);
    assert_eq!(b["challenge"]["gen"]["ctx"], 8192);
}

#[test]
fn evals_asks_to_unload_then_starts_with_unload() {
    let mut h = evals_h();
    h.lab = rich_lab();
    let lab = h.lab.clone();
    h.brain.on("POST", "/api/lab/challenge", json!({ "needUnload": true, "names": ["Qwen3.6 35B"] }));
    h.with(|t, net| { t.from = "qwen-4b".into(); t.run(net, &lab, false); });
    assert_eq!(h.tool.ask_unload, Some(vec!["Qwen3.6 35B".to_string()]));
    h.frame();
    h.brain.on("POST", "/api/lab/challenge", json!({ "started": {} }));
    h.with(|t, net| t.run(net, &lab, true));
    let c = h.brain.calls("POST", "/api/lab/challenge");
    assert_eq!(c[1].body["unload"], true);
    assert!(h.tool.ask_unload.is_none());
}

#[test]
fn evals_shows_refusals_and_http_errors() {
    let mut h = evals_h();
    h.lab = rich_lab();
    let lab = h.lab.clone();
    h.brain.fail("POST", "/api/lab/challenge", 403, "Lab jobs only work on this computer.");
    h.with(|t, net| { t.from = "qwen-4b".into(); t.run(net, &lab, false); });
    assert!(h.tool.msg.contains("only work on this computer"), "{}", h.tool.msg);
    h.frame();
    h.brain.on("POST", "/api/lab/challenge", json!({ "ok": false, "why": "Tick at least one challenge." }));
    h.with(|t, net| t.run(net, &lab, false));
    assert_eq!(h.tool.msg, "Tick at least one challenge.");
    h.frame();
}

#[test]
fn evals_queue_adds_the_same_request() {
    let mut h = evals_h();
    h.lab = rich_lab();
    let lab = h.lab.clone();
    h.brain.on("POST", "/api/lab/queue", json!({ "queue": { "items": [] } }));
    h.with(|t, net| { t.from = "qwen-4b".into(); t.wobble = true; t.queue(net, &lab); });
    let b = &h.brain.calls("POST", "/api/lab/queue")[0].body;
    assert_eq!(b["add"]["kind"], "challenge");
    assert_eq!(b["add"]["label"], "Challenges for Qwen3.5 4B (wobble)");
    assert_eq!(b["add"]["body"]["challenge"]["from"], "qwen-4b");
    assert_eq!(h.tool.note, "Added to the queue.");
}

#[test]
fn evals_recheck_and_stop() {
    let mut h = evals_h();
    h.lab = rich_lab();
    h.brain.on("POST", "/api/lab/recheck", json!({ "on": true, "last": null }));
    h.with(|t, net| t.set_recheck(net, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/recheck")[0].body, json!({ "on": true }));
    assert_eq!(h.tool.recheck.as_ref().unwrap()["on"], true);
    h.with(|t, net| t.stop(net));
    assert_eq!(h.brain.calls("POST", "/api/lab/stop")[0].body, json!({}));
    h.frame();
}

#[test]
fn evals_compare_fetches_the_table_and_saves_it() {
    let mut h = evals_h();
    h.load();
    h.brain.on("POST", "/api/lab/compare", json!({ "table": { "names": ["A", "B"], "rows": [ { "label": "Lab test", "values": [70, null], "diffText": "-2" } ] }, "file": "compare-1.csv" }));
    h.with(|t, net| t.pick_measure(net, "a/measure.json", true));
    assert!(h.brain.calls("POST", "/api/lab/compare").is_empty(), "one pick is not enough");
    h.with(|t, net| t.pick_measure(net, "a/measure-parent.json", true));
    let c = h.brain.calls("POST", "/api/lab/compare");
    assert_eq!(c[0].body, json!({ "ids": ["a/measure.json", "a/measure-parent.json"] }));
    assert_eq!(h.tool.table["names"][1], "B");
    h.frame();
    h.with(|t, net| t.save_compare(net, "csv"));
    assert_eq!(h.brain.calls("POST", "/api/lab/compare")[1].body, json!({ "ids": ["a/measure.json", "a/measure-parent.json"], "save": "csv" }));
    assert_eq!(h.tool.saved, "compare-1.csv");
    h.with(|t, net| t.pick_measure(net, "a/measure.json", false));
    assert!(h.tool.table.is_null());
    h.frame();
}

#[test]
fn evals_own_packs_import_and_delete() {
    let mut h = evals_h();
    h.lab = rich_lab();
    h.brain.on("POST", "/api/lab/mypack/import", json!({ "ok": true, "id": "my:x", "count": 3 }));
    h.with(|t, net| { t.import_text = "{\"title\":\"X\"}".into(); t.import_pack(net); });
    assert_eq!(h.brain.calls("POST", "/api/lab/mypack/import")[0].body, json!({ "text": "{\"title\":\"X\"}" }));
    assert_eq!(h.tool.pack_msg, "Imported, 3 questions.");
    assert!(h.tool.import_text.is_empty());
    h.brain.on("POST", "/api/lab/mypack/import", json!({ "ok": false, "problems": ["Item 1: no question.", "No title."] }));
    h.with(|t, net| { t.import_text = "{}".into(); t.import_pack(net); });
    assert_eq!(h.tool.pack_msg, "Item 1: no question. No title.");
    h.tool.ask_delete("my:mine");
    h.frame();
    h.brain.on("POST", "/api/lab/mypack/delete", json!({ "deleted": "my:mine" }));
    h.with(|t, net| t.delete_pack(net, "my:mine"));
    assert_eq!(h.brain.calls("POST", "/api/lab/mypack/delete")[0].body, json!({ "id": "my:mine" }));
    assert_eq!(h.tool.pack_msg, "Deleted.");
    assert!(h.tool.ask_del.is_empty());
    h.brain.fail("POST", "/api/lab/mypack/delete", 500, "That pack isn't here.");
    h.with(|t, net| t.delete_pack(net, "my:mine"));
    assert_eq!(h.tool.pack_msg, "That pack isn't here.");
    h.frame();
}

#[test]
fn evals_question_log_shows_and_saves() {
    let mut h = evals_h();
    h.lab = rich_lab();
    h.brain.on("POST", "/api/lab/challenge/log", json!({ "rows": [ { "pack": "quiz", "run": 1, "q": "2+2?", "answer": "4", "ok": true }, { "pack": "quiz", "run": 1, "q": "Capital?", "answer": "Lyon", "ok": false }, { "pack": "quiz", "run": 1, "q": "Again?", "answer": "x", "ok": "2 of 3" } ], "total": 3 }));
    h.with(|t, net| t.toggle_log(net, "c1"));
    assert_eq!(h.brain.calls("POST", "/api/lab/challenge/log")[0].body, json!({ "id": "c1" }));
    assert_eq!(h.tool.logs["c1"]["total"], 3);
    h.frame();
    h.tool.only_misses.insert("c1".into(), false);
    h.frame();
    h.brain.on("POST", "/api/lab/challenge/log", json!({ "file": "c1-log.csv" }));
    h.with(|t, net| t.save_log(net, "c1", "csv"));
    assert_eq!(h.brain.calls("POST", "/api/lab/challenge/log")[1].body, json!({ "id": "c1", "save": "csv" }));
    assert_eq!(h.tool.log_msg["c1"], "Saved as c1-log.csv in the Lab's results folder.");
    h.with(|t, net| t.toggle_log(net, "c1"));
    assert!(!h.tool.logs.contains_key("c1"));
    assert_eq!(h.brain.calls("POST", "/api/lab/challenge/log").len(), 2, "hiding sends nothing");
    h.brain.fail("POST", "/api/lab/challenge/log", 500, "There's no log for that run.");
    h.with(|t, net| t.toggle_log(net, "c1"));
    assert_eq!(h.tool.log_msg["c1"], "There's no log for that run.");
    h.frame();
}

#[test]
fn evals_saves_the_board_and_a_run_table() {
    let mut h = evals_h();
    h.lab = rich_lab();
    let lab = h.lab.clone();
    h.brain.on("POST", "/api/lab/save", json!({ "file": "lab-scoreboard.md" }));
    h.tool.open_save("board");
    h.frame();
    h.with(|t, net| t.save(net, &lab, "board"));
    let b = &h.brain.calls("POST", "/api/lab/save")[0].body;
    assert_eq!(b["title"], "Lab leaderboard by class");
    assert_eq!(b["format"], "md");
    assert_eq!(b["hardware"], false);
    assert_eq!(b["head"][0], "Class");
    assert_eq!(b["rows"].as_array().unwrap().len(), 3);
    assert_eq!(h.tool.saves["board"].saved, "lab-scoreboard.md");

    h.tool.board.by = "all".into();
    h.tool.saves.get_mut("board").unwrap().format = "csv".into();
    h.tool.saves.get_mut("board").unwrap().hardware = true;
    h.with(|t, net| t.save(net, &lab, "board"));
    let b = &h.brain.calls("POST", "/api/lab/save")[1].body;
    assert_eq!(b["title"], "Lab scoreboard");
    assert_eq!(b["format"], "csv");
    assert_eq!(b["hardware"], true);
    assert_eq!(b["head"].as_array().unwrap().len(), 1 + 5 + 2, "every pack as a column when saving");

    h.brain.fail("POST", "/api/lab/save", 500, "There's nothing to save yet.");
    h.with(|t, net| t.save(net, &lab, "c1"));
    let b = &h.brain.calls("POST", "/api/lab/save")[2].body;
    assert_eq!(b["title"], "Challenges for Qwen 4B");
    assert_eq!(b["rows"][0], json!(["Quick quiz", "70", "28 of 40"]));
    assert_eq!(b["rows"][2][2], "skipped");
    assert_eq!(h.tool.saves["c1"].error, "There's nothing to save yet.");
    h.frame();
}

#[test]
fn evals_scoreboard_sorts_filters_and_folds_more_benchmarks() {
    let lab = rich_lab();
    let mut bd = evals::board::Board::default();
    let cols = evals::board::cols(&lab, false);
    assert_eq!(cols.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), vec!["quiz", "reasoning", "__more", "guard"]);
    assert_eq!(cols[2].1, "More benchmarks (2)");
    assert_eq!(cols[3].1, "Guard rails (not counted)");
    assert_eq!(evals::board::cols(&lab, true).len(), 5);

    let t = bd.all_table(&lab, false);
    assert_eq!(t.rows.iter().map(|r| r[0].as_str()).collect::<Vec<_>>(), vec!["Old one", "Qwen 35B", "Qwen 4B"]);
    assert_eq!(t.rows[2][1], "70 ± 3");
    assert_eq!(t.rows[2][3], "60 (2 of 2)", "more = mean of hard and jobspeed");
    bd.sort_by("quiz");
    assert!(bd.down);
    let t = bd.all_table(&lab, false);
    assert_eq!(t.rows[0][0], "Qwen 35B");
    bd.sort_by("quiz");
    assert!(!bd.down);
    assert_eq!(bd.all_table(&lab, false).rows[0][0], "Old one");

    let classes = bd.classes(&lab);
    assert_eq!(classes.iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), vec!["Up to 8B", "8B to 40B", "Not placed yet"]);
    bd.kind = "moe".into();
    assert_eq!(bd.class_rows(&lab).len(), 1);
    bd.kind = "all".into(); bd.here = true;
    assert_eq!(bd.class_rows(&lab).len(), 1);
    bd.here = false; bd.fits = true;
    assert_eq!(bd.class_rows(&lab).len(), 1, "only the 2.5 GB model fits a 16 GB card... and the 20.1 GB one does not");
    let ct = bd.class_table(&lab);
    assert_eq!(ct.rows[0][2], "65");
    assert!(ct.rows[0].iter().any(|c| c == "60 (older test)"));
    assert_eq!(evals::board::with_wobble(&lab["scores"][0], "jobspeed"), "12 s (80 right)");

    // Every view draws.
    let mut h = evals_h();
    h.lab = lab;
    for (by, kind, here, fits, wide) in [("class", "all", false, false, false), ("class", "dense", true, true, true), ("all", "all", false, false, true), ("all", "all", false, false, false)] {
        h.tool.board.by = by.into(); h.tool.board.kind = kind.into(); h.tool.board.here = here; h.tool.board.fits = fits; h.tool.board.wide = wide;
        h.frame();
    }
}

#[test]
fn evals_run_again_fills_the_form_and_events_reload() {
    let mut h = evals_h();
    let lab = rich_lab();
    h.tool.apply_again(&json!({ "from": "qwen-35b", "packs": ["quiz", "hard"], "bench": true }), &lab);
    assert_eq!(h.tool.from, "qwen-35b");
    assert_eq!(h.tool.packs, vec!["quiz", "hard"]);
    assert!(h.tool.bench);
    h.tool.apply_again(&json!({ "from": "gone", "packs": [] }), &lab);
    assert!(h.tool.from.is_empty());
    h.event(json!({ "type": "lab", "run": { "kind": "challenge", "state": "running" } }));
    assert!(h.brain.calls("GET", "/api/lab/measures").is_empty());
    h.event(json!({ "type": "lab", "run": { "kind": "challenge", "state": "done" } }));
    assert_eq!(h.brain.calls("GET", "/api/lab/measures").len(), 1);
    assert_eq!(h.brain.calls("GET", "/api/lab/brain-scores").len(), 1);
}

#[test]
fn evals_failed_reads_draw() {
    let mut h = ToolHarness::new(Evals::default());
    h.brain.fail("GET", "/api/lab/measures", 500, "no");
    h.brain.fail("GET", "/api/lab/brain-scores", 500, "no");
    h.load();
    assert!(h.tool.measures.is_empty());
    assert!(h.tool.brain_scores.is_null());
    h.frame();
}

// ---------------- Pairwise evaluation ----------------

fn plus_view() -> Value {
    json!({
        "extras": { "hoverWords": false, "tellPhone": true, "saveQuestions": false },
        "taste": {
            "questions": ["Explain a black hole.", "Write a haiku."], "min": 3, "max": 20, "judgeMin": 20,
            "waiting": [ { "id": "p1", "q": "Write a haiku.", "left": "Rain on glass.", "right": "Monday again." } ],
            "recent": [ { "q": "x", "left": "Qwen 4B", "right": "Qwen 35B", "picked": "Qwen 35B" } ],
            "ranking": [ { "name": "Qwen 35B", "rating": 1012, "wins": 1, "losses": 0, "ties": 0 }, { "name": "Qwen 4B", "rating": 988, "wins": 0, "losses": 1, "ties": 0 } ],
            "picked": 1,
            "judges": [ { "judge": { "id": "qwen-35b", "name": "Qwen 35B" }, "line": "It agreed with you 85% of the time.", "flips": 2, "of": 20 } ],
            "jobSpeed": [ { "name": "Qwen 4B", "seconds": 12, "score": 80 } ]
        },
        "beforeAfter": { "t1": { "can": true, "done": true } },
        "safety": { "m1": null, "f1": { "declined": 14, "of": 15, "missed": ["weapons"] } },
        "shared": { "Fast coder": { "startBrain": "Qwen 4B", "scores": { "labTest": 70, "startBrain": 72, "sizeGB": 2.5, "wordsASecond": 90 } } }
    })
}

fn judge_h() -> ToolHarness<Judge> {
    let mut h = ToolHarness::new(Judge::default());
    h.brain.on("GET", "/api/lab/plus", plus_view());
    h.lab = rich_lab();
    h
}

#[test]
fn judge_loads_the_plus_view_and_draws() {
    let mut h = judge_h();
    assert_eq!(h.tool.title(), "Pairwise evaluation");
    h.frame();
    h.load();
    assert_eq!(h.brain.calls("GET", "/api/lab/plus").len(), 1);
    assert_eq!(h.tool.v["taste"]["picked"], 1);
    h.frame();
    h.tool.again = json!({ "kind": "make", "was": { "name": "Fast coder", "from": "qwen-4b" }, "recipe": { "name": "Fast coder 2", "from": "qwen-35b" } });
    h.tool.shared = json!({ "file": "fast-coder.bob-recipe.json", "recipe": { "bob": "lab-recipe" } });
    h.tool.recipe_pick = "Fast coder".into();
    h.tool.clean.plan = json!({ "total": 10, "exact": 1, "near": 1, "left": 8, "examples": [ { "exact": true, "b": "Hi" } ], "backup": true });
    h.frame();
}

#[test]
fn judge_failed_read_shows_the_error() {
    let mut h = ToolHarness::new(Judge::default());
    h.brain.fail("GET", "/api/lab/plus", 500, "Lab broke");
    h.load();
    assert_eq!(h.tool.msg, "Lab broke");
    h.frame();
}

#[test]
fn judge_taste_test_plans_starts_and_unloads() {
    let mut h = judge_h();
    h.load();
    h.brain.on("POST", "/api/lab/plus/taste/plan", json!({ "problems": [], "notes": ["Each model answers 12."], "count": 12 }));
    h.with(|t, net| { t.taste_a = "qwen-4b".into(); t.taste_b = "qwen-35b".into(); t.plan_taste(net); });
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/taste/plan")[0].body, json!({ "a": "qwen-4b", "b": "qwen-35b", "questions": "" }));
    assert_eq!(h.tool.taste_plan["count"], 12);
    h.frame();
    h.brain.on("POST", "/api/lab/plus/taste/start", json!({ "needUnload": true, "names": ["Bob's model"] }));
    h.with(|t, net| t.start_taste(net, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/taste/start")[0].body, json!({ "a": "qwen-4b", "b": "qwen-35b", "questions": "", "unload": false }));
    assert_eq!(h.tool.ask_unload, Some(("taste".to_string(), vec!["Bob's model".to_string()])));
    h.frame();
    h.brain.on("POST", "/api/lab/plus/taste/start", json!({ "id": "lab-x", "state": "running" }));
    h.brain.clear();
    h.with(|t, net| t.unload_and_start(net));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/taste/start")[0].body["unload"], true);
    assert!(h.tool.ask_unload.is_none());
    assert_eq!(h.brain.calls("GET", "/api/lab/plus").len(), 1, "started: read again");
    h.brain.fail("POST", "/api/lab/plus/taste/start", 403, "Lab jobs only work on this computer.");
    h.with(|t, net| t.start_taste(net, false));
    assert_eq!(h.tool.msg, "Lab jobs only work on this computer.");
    h.frame();
}

#[test]
fn judge_pick_forget_and_judge_check() {
    let mut h = judge_h();
    h.load();
    h.brain.on("POST", "/api/lab/plus/pick", json!({ "left": "Qwen 4B", "right": "Qwen 35B", "picked": "Qwen 35B" }));
    h.with(|t, net| t.pick(net, "p1", "right"));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/pick")[0].body, json!({ "id": "p1", "side": "right" }));
    assert_eq!(h.tool.note, "You picked Qwen 35B.");
    assert_eq!(h.brain.calls("GET", "/api/lab/plus").len(), 2);
    h.brain.on("POST", "/api/lab/plus/pick", json!({ "picked": "tie" }));
    h.with(|t, net| t.pick(net, "p1", "tie"));
    assert_eq!(h.tool.note, "About the same.");
    h.with(|t, net| t.forget(net));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/taste/forget")[0].body, json!({}));
    h.brain.on("POST", "/api/lab/plus/judge/plan", json!({ "problems": ["Pick the better answer in at least 20 pairs first (you have 1)."], "notes": [] }));
    h.with(|t, net| { t.judge = "qwen-35b".into(); t.plan_judge(net); });
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/judge/plan")[0].body, json!({ "judge": "qwen-35b" }));
    assert_eq!(h.tool.judge_plan["problems"].as_array().unwrap().len(), 1);
    h.frame();
    h.brain.on("POST", "/api/lab/plus/judge/start", json!({ "id": "j" }));
    h.with(|t, net| t.start_judge(net, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/judge/start")[0].body, json!({ "judge": "qwen-35b", "unload": false }));
}

#[test]
fn judge_run_again_opens_build_or_benchmarks() {
    let mut h = judge_h();
    h.load();
    h.brain.on("POST", "/api/lab/plus/again", json!({ "kind": "challenge", "challenge": { "from": "qwen-4b", "packs": ["quiz"], "bench": false } }));
    h.with(|t, net| t.again(net, "c1"));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/again")[0].body, json!({ "run": "c1" }));
    assert_eq!(h.tool.again["kind"], "challenge");
    h.frame();
    let ((), open, _) = with_net(&mut h, |t, net| t.reply("again", Ok(json!({ "kind": "challenge", "challenge": { "from": "qwen-4b", "packs": [] } })), net));
    assert_eq!(open, Some("evals"));
    let ((), open, _) = with_net(&mut h, |t, net| t.reply("again", Ok(json!({ "kind": "make", "was": { "name": "A" }, "recipe": { "name": "A 2" } })), net));
    assert_eq!(open, Some("build"));
    h.frame();
    let ((), open, _) = with_net(&mut h, |t, net| t.reply("again", Ok(json!({ "ok": false, "why": "That job isn't on the list any more." })), net));
    assert_eq!(open, None);
    assert_eq!(h.tool.msg, "That job isn't on the list any more.");
}

#[test]
fn judge_recipe_changes_in_plain_words() {
    let was = json!({ "from": "a", "smaller": { "files": ["Q4_K_M"], "cut": { "how": "usage", "keep": 64 } }, "test": { "compare": true } });
    let now = json!({ "from": "b", "smaller": { "files": ["Q4_K_M", "Q5_K_M"], "cut": { "how": "usage", "keep": 48 } }, "test": { "compare": false } });
    let ch = judge::recipe_changes(&was, &now, |id| id.to_uppercase());
    assert_eq!(ch, vec!["Start model: A to B", "Experts kept per layer: 64 to 48", "Quantization types: Q4_K_M to Q4_K_M, Q5_K_M", "Evaluate the start model too: on to off"]);
    assert!(judge::recipe_changes(&was, &was, |x| x.to_string()).is_empty());
}

#[test]
fn judge_before_after_and_safety() {
    let mut h = judge_h();
    h.load();
    h.brain.on("POST", "/api/lab/plus/before-after", json!({ "result": { "lessons": "Coding set", "rows": [ { "q": "Hi?", "before": "Hello", "after": "Hi there", "same": false }, { "q": "2+2", "before": "4", "after": "4", "same": true } ] } }));
    h.with(|t, net| t.before_after(net, "t1"));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/before-after")[0].body, json!({ "run": "t1" }));
    assert!(h.tool.ba.contains_key("t1"));
    h.frame();
    h.with(|t, net| t.before_after(net, "t1"));
    assert!(!h.tool.ba.contains_key("t1"), "a second press hides it");
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/before-after").len(), 1);
    // Not done yet: starts the job, and the unload question routes back to it.
    h.tool.v["beforeAfter"]["t1"]["done"] = json!(false);
    h.brain.on("POST", "/api/lab/plus/before-after/start", json!({ "needUnload": true, "names": ["M"] }));
    h.with(|t, net| t.before_after(net, "t1"));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/before-after/start")[0].body, json!({ "run": "t1" }));
    assert_eq!(h.tool.ask_unload.as_ref().unwrap().0, "ba:t1");
    h.frame();
    h.brain.on("POST", "/api/lab/plus/before-after/start", json!({ "id": "x" }));
    h.with(|t, net| t.unload_and_start(net));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/before-after/start")[1].body, json!({ "run": "t1", "unload": true }));

    h.brain.on("POST", "/api/lab/plus/safety/start", json!({ "needUnload": true, "names": ["M"] }));
    h.with(|t, net| t.safety(net, "f1", false));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/safety/start")[0].body, json!({ "run": "f1" }));
    assert_eq!(h.tool.ask_unload.as_ref().unwrap().0, "safety:f1");
    h.frame();
    h.brain.on("POST", "/api/lab/plus/safety/start", json!({ "id": "x" }));
    h.with(|t, net| t.unload_and_start(net));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/safety/start")[1].body, json!({ "run": "f1", "unload": true }));
    h.frame();
}

#[test]
fn judge_recipe_files_share_and_load() {
    let mut h = judge_h();
    h.load();
    h.brain.on("POST", "/api/lab/plus/recipe/share", json!({ "file": "fast-coder.bob-recipe.json", "recipe": { "bob": "lab-recipe", "v": 1, "name": "Fast coder" } }));
    h.with(|t, net| { t.recipe_pick = "Fast coder".into(); t.share_recipe(net); });
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/recipe/share")[0].body, json!({ "name": "Fast coder" }));
    assert_eq!(h.tool.shared["file"], "fast-coder.bob-recipe.json");
    h.frame();
    h.brain.on("POST", "/api/lab/plus/recipe/load", json!({ "name": "Fast coder", "notes": ["Lessons are your own pick."] }));
    let ((), _, reload) = with_net(&mut h, |t, net| { t.recipe_text = "{\"bob\":\"lab-recipe\"}".into(); t.load_recipe(net); });
    assert!(!reload);
    h.settle();
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/recipe/load")[0].body, json!({ "text": "{\"bob\":\"lab-recipe\"}" }));
    assert!(h.tool.recipe_msg.starts_with("Loaded Fast coder."), "{}", h.tool.recipe_msg);
    h.brain.fail("POST", "/api/lab/plus/recipe/load", 500, "That file isn't a Bob Lab recipe.");
    h.with(|t, net| { t.recipe_text = "x".into(); t.load_recipe(net); });
    assert_eq!(h.tool.recipe_msg, "That file isn't a Bob Lab recipe.");
    h.frame();
}

#[test]
fn judge_clean_repeats_plan_clean_and_undo() {
    let mut h = judge_h();
    h.load();
    h.tool.pick_clean("s1");
    h.brain.on("POST", "/api/lab/plus/clean/plan", json!({ "id": "s1", "total": 300, "exact": 4, "near": 2, "left": 294, "examples": [ { "exact": false, "a": "x", "b": "y" } ], "backup": false }));
    h.with(|t, net| t.clean_look(net));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/clean/plan")[0].body, json!({ "id": "s1" }));
    assert_eq!(h.tool.clean.plan["left"], 294);
    h.frame();
    h.brain.on("POST", "/api/lab/plus/clean", json!({ "id": "s1", "removed": 6, "left": 294 }));
    h.with(|t, net| t.clean_go(net));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/clean")[0].body, json!({ "id": "s1" }));
    assert_eq!(h.tool.clean.done, "Removed 6 examples; 294 left.");
    h.brain.on("POST", "/api/lab/plus/clean/undo", json!({ "id": "s1", "restored": true }));
    h.with(|t, net| t.clean_undo(net));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/clean/undo")[0].body, json!({ "id": "s1" }));
    assert_eq!(h.tool.clean.done, "The dataset is back as it was before the clean.");
    h.brain.fail("POST", "/api/lab/plus/clean", 500, "The Lab is busy with a job.");
    h.with(|t, net| t.clean_go(net));
    assert_eq!(h.tool.msg, "The Lab is busy with a job.");
    h.frame();
}

#[test]
fn judge_switches_and_saved_questions() {
    let mut h = judge_h();
    h.load();
    h.brain.on("POST", "/api/lab/plus/switch", json!({ "extras": { "hoverWords": true, "tellPhone": true, "saveQuestions": false } }));
    h.with(|t, net| t.switch(net, "hoverWords", true));
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/switch")[0].body, json!({ "key": "hoverWords", "on": true }));
    assert_eq!(h.tool.v["extras"]["hoverWords"], true);
    h.brain.on("POST", "/api/lab/plus/question", json!({ "saved": true, "count": 4, "pack": "my:my-questions" }));
    h.with(|t, net| { t.q_text = "What is 6 x 7?".into(); t.q_check = "number".into(); t.q_answer = "42".into(); t.save_question(net); });
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/question")[0].body, json!({ "q": "What is 6 x 7?", "check": "number", "a": 42.0 }));
    assert_eq!(h.tool.q_msg, "Saved. My questions has 4 now.");
    h.with(|t, net| { t.q_text = "Say hi".into(); t.q_check = "answers".into(); t.q_answer = "ignored".into(); t.save_question(net); });
    assert_eq!(h.brain.calls("POST", "/api/lab/plus/question")[1].body, json!({ "q": "Say hi", "check": "answers" }));
    h.brain.fail("POST", "/api/lab/plus/question", 500, "There's no question to save.");
    h.with(|t, net| { t.q_text = "x".into(); t.save_question(net); });
    assert_eq!(h.tool.q_msg, "There's no question to save.");
    h.frame();
}

#[test]
fn judge_reads_again_when_its_jobs_end() {
    let mut h = judge_h();
    h.event(json!({ "type": "lab", "run": { "kind": "taste", "state": "running" } }));
    h.event(json!({ "type": "lab", "run": { "kind": "challenge", "state": "done" } }));
    assert!(h.brain.calls("GET", "/api/lab/plus").is_empty());
    for k in judge::KINDS { h.event(json!({ "type": "lab", "run": { "kind": k, "state": "done" } })); }
    assert_eq!(h.brain.calls("GET", "/api/lab/plus").len(), 4);
}

#[test]
fn held_out_swing_and_drift_lines() {
    let sw = json!({ "rounds": 3, "scores": [70, 64, 67], "low": 64, "high": 70, "mean": 67, "swing": 6 });
    assert_eq!(evals::swing_line(&sw), "Held-out jobs: 67 over 3 rounds (70, 64, 67), a swing of 6 points.");
    let d = json!({ "vs": "F16", "ppl": 8.4, "basePpl": 7.92, "kld": 0.031, "sameTop": 95, "step": 6.06, "bar": "fails" });
    assert_eq!(lightsmith_page_lab::kit::drift_line(&d), "Drift from the parent: perplexity 8.40 against 7.92 for the F16 parent (+6.1%), KLD 0.0310 vs F16, same top token 95.0%. Quality bar: fails.");
    assert_eq!(lightsmith_page_lab::kit::drift_line(&Value::Null), "");
}
