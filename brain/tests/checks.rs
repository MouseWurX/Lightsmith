// Bob's loop checks against Node's own answers: tests/golden/checks.json is made by tests/prompts/gen-checks.mjs, which
// calls each exported check in Bob's source on a list of sentences, asks and whole turns. Every answer must match.

use lightsmith_brain::agent::guards::{self, Action, Off, TurnView};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::PathBuf;

fn golden() -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/checks.json");
    let text = std::fs::read_to_string(&p).expect("tests/golden/checks.json").replace("\r\n", "\n");
    serde_json::from_str(&text).unwrap()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn actions(k: &str) -> Vec<Action> {
    let a = |name: &str, args: Value, ok: bool, text: &str| Action::new(name, &args, ok, text);
    match k {
        "none" => vec![],
        "read" => vec![a("read_file", json!({"path": "plan.md"}), true, "# Garden plan\n\nPlant the tomatoes after the last frost. 120 lines, 3 errors.")],
        "edit" => vec![a("edit_file", json!({"path": "config.toml"}), true, "Changed config.toml.")],
        "sent" => vec![a("send_discord", json!({"text": "hi"}), true, "Sent.")],
        "failed" => {
            let mut img = a("make_image", json!({"prompt": "cat"}), true, "Made it.");
            img.files = vec!["/x/cat.png".into()];
            vec![a("write_file", json!({"path": "/home/u/a.txt"}), false, "Error: EACCES permission denied"), img]
        }
        "forget" => vec![a("forget_topic", json!({"topic": "tea"}), true, "Nothing to forget about tea.")],
        _ => panic!("{k}"),
    }
}

/// What Node's ledger keeps as the seen text (the raw result, not clipped like Action.text is).
fn seen(k: &str) -> Vec<String> {
    match k {
        "none" => vec![],
        "read" => vec!["# Garden plan\n\nPlant the tomatoes after the last frost. 120 lines, 3 errors.".into()],
        "edit" => vec!["Changed config.toml.".into()],
        "sent" => vec!["Sent.".into()],
        "failed" => vec!["Error: EACCES permission denied".into(), "Made it.".into()],
        "forget" => vec!["Nothing to forget about tea.".into()],
        _ => panic!("{k}"),
    }
}

#[test]
fn checks_match_node() {
    let g = golden();
    let mut off = vec![Off { key: "web".into(), name: "Web search".into(), r#where: "Settings, Tools".into(), words: None }];
    off.extend(guards::more_switches_off(&json!({"userName": "Sam"})));
    let mut bad: Vec<String> = Vec::new();
    let mut n = 0;
    let mut check = |what: String, got: Value, want: &Value| {
        n += 1;
        let want = &lightsmith_brain::agent::house::value_as_lightsmith(want); // Lightsmith's wording (agent/house.rs)
        if &got != want {
            bad.push(format!("{what}\n   node: {want}\n   rust: {got}"));
        }
    };
    for t in g["texts"].as_array().unwrap() {
        let x = s(&t["t"]);
        check(format!("claimsPcAction {x:?}"), json!(guards::claims_pc_action(x)), &t["claimsPc"]);
        check(format!("claimsObservation {x:?}"), json!(guards::claims_observation(x)), &t["observe"]);
        check(format!("saysCant {x:?}"), json!(guards::says_cant(x)), &t["cant"]);
        check(format!("promisesAction {x:?}"), json!(guards::promises_action(x)), &t["promise"]);
        check(format!("cantReason {x:?}"), json!(guards::cant_reason(x, &[])), &t["cantReason"]);
        check(format!("isRefusal {x:?}"), json!(guards::is_refusal(x)), &t["refusal"]);
        for k in ["none", "read", "edit", "sent", "failed", "forget"] {
            let acts = actions(k);
            let got = guards::said_not_done(x, &acts, &off, &HashSet::new());
            let want = &t["saidNotDone"][k];
            let want2 = if want.is_null() { Value::Null } else { json!([want["kind"], want["note"]]) };
            check(format!("saidNotDone {x:?} [{k}]"), got.map(|(a, b)| json!([a, b])).unwrap_or(Value::Null), &want2);
            let got = guards::check_record(x, &acts, &seen(k), &[], false).map(|r| json!({"notes": r.notes, "kinds": r.kinds, "strike": r.strike})).unwrap_or(Value::Null);
            let want = &t["record"][k];
            let want2 = if want.is_null() { Value::Null } else { json!({"notes": want["notes"], "kinds": want["kinds"], "strike": want["strike"] == true}) };
            check(format!("checkRecord {x:?} [{k}]"), got, &want2);
            let got = guards::check_record(x, &acts, &seen(k), &[], true).map(|r| json!({"notes": r.notes, "kinds": r.kinds, "strike": r.strike})).unwrap_or(Value::Null);
            let want = &t["recordNothing"][k];
            let want2 = if want.is_null() { Value::Null } else { json!({"notes": want["notes"], "kinds": want["kinds"], "strike": want["strike"] == true}) };
            check(format!("checkRecord nothing {x:?} [{k}]"), got, &want2);
        }
    }
    for a in g["asks"].as_array().unwrap() {
        let x = s(&a["a"]);
        let got = guards::expect_from(x, false).map(|e| {
            let mut o = json!({"kind": e.kind, "words": e.words});
            if !e.also.is_empty() {
                o["also"] = json!(e.also);
            }
            o
        });
        check(format!("expectFrom {x:?}"), got.unwrap_or(Value::Null), &a["expect"]);
        check(format!("fileAsked {x:?}"), json!(guards::file_asked(x)), &a["fileAsked"]);
        check(format!("askedSteps {x:?}"), json!(guards::asked_steps(x)), &a["steps"]);
        for (reply, want) in a["handOff"].as_object().unwrap() {
            check(format!("handOffPromise {x:?} / {reply:?}"), json!(guards::hand_off_promise(x, reply, &|_| false)), want);
        }
    }
    for e in g["errors"].as_array().unwrap() {
        check(format!("errorHint {} {:?}", s(&e["name"]), s(&e["text"])), json!(guards::error_hint(s(&e["name"]), s(&e["text"]))), &e["hint"]);
    }
    for t in g["turns"].as_array().unwrap() {
        let (ask, reply, k) = (s(&t["ask"]), s(&t["reply"]), s(&t["actions"]));
        let acts = actions(k);
        let ex = guards::expect_from(ask, false);
        let steps = guards::asked_steps(ask);
        let view = TurnView { who: "Sam", turn_text: ask, expect: ex.as_ref(), actions: &acts, outputs: 0, nudged: t["nudged"] == 1, claim_checked: false, steps_asked: &steps, usable: &|_| true, exists: &|_| false, tool_help: true };
        let got = guards::after_turn(&view, reply).map(|v| {
            let mut o = serde_json::Map::new();
            if let Some(n) = v.nudge {
                o.insert("nudge".into(), json!(n));
                o.insert("groups".into(), json!(v.groups));
            }
            if let Some(n) = v.note {
                o.insert("note".into(), json!(n));
            }
            if v.strike {
                o.insert("strike".into(), json!("claim"));
            }
            Value::Object(o)
        });
        let mut want = t["verdict"].clone();
        if let Some(o) = want.as_object_mut() {
            o.sort_keys();
        }
        let got = got.map(|mut g| {
            g.as_object_mut().unwrap().sort_keys();
            g
        });
        check(format!("afterTurn {ask:?} / {reply:?} [{k}, nudged {}]", t["nudged"]), got.unwrap_or(Value::Null), &want);
    }
    let schema = &g["schema"];
    for c in g["checks"].as_array().unwrap() {
        let (args, fixed, problems) = guards::check_args(schema, &c["args"]);
        check(format!("checkArgs {}", c["args"]), json!({"args": args, "fixed": fixed, "problems": problems}), &c["out"]);
    }
    for k in g["nearKeys"].as_array().unwrap() {
        check(format!("nearKey {} {}", k["name"], k["args"]), json!(guards::near_key(s(&k["name"]), &k["args"])), &k["key"]);
    }
    let total = n;
    assert!(bad.is_empty(), "{} of {total} checks differ from Node:\n{}", bad.len(), bad.join("\n"));
    eprintln!("checks: {total} answers as Node");
}
