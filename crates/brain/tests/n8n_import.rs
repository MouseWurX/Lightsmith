//! n8n workflows brought in as routines (crates/brain/src/n8n_import.rs), compared with what Bob's importer made of the same
//! workflows (golden/n8n-import.json, recorded by n8n/record.mjs). Steps, wires, fields and counts must match; the words
//! of the report are Lightsmith's, by the pairs below.

use lightsmith_brain::{js, n8n_import, routines};
use serde_json::{json, Value};

/// Bob's words and Lightsmith's, in the order they are put in.
const WORDS: &[(&str, &str)] = &[
    ("came across as Bob's own boxes (or", "came across (or"),
    ("of 1 step came across (or weren't", "of 1 step came across (or wasn't"),
    ("(the pink \"Needs replacing\" boxes and", "(the \"Needs replacing\" steps and"),
    ("1 thing work a bit differently; they're listed below.", "1 thing works a bit differently; see the list below."),
    ("work a bit differently; they're listed below.", "work a bit differently; see the list below."),
    ("Check every box before", "Check every step before"),
    ("a routine can hold (120 boxes)", "a routine can hold (120)"),
    ("It asks Bob's own small brain instead of an online AI.", "It asks the small local model instead of an online AI."),
    ("the e-mail account set in Bob's Settings", "the email account set in Settings"),
    ("e-mail", "email"),
    ("n8n split the data into items; Bob splits the text into lines and repeats the next steps for each line.", "n8n split the data into items. Here the text is split into lines and the next steps repeat for each line."),
    ("a formula Bob couldn't turn into a value", "a formula that couldn't be turned into a value"),
    ("with a time start instead", "with a Schedule start instead"),
    ("Bob's routines only read pages", "routines only read pages"),
    ("Bob doesn't run code from an import. Rebuild it with Make text,", "code from an import never runs. Rebuild it with Text,"),
    ("Bob only starts for new files", "Routines only start for new files"),
    ("Bob can't listen for that, so", "Routines can't listen for that, so"),
    ("Change the start box if", "Change the start step if"),
    ("(For chatting with an AI, Bob's own chat already does that: routines are for jobs that run by themselves.)", "(To chat with a model, use Chat: routines are for jobs that run by themselves.)"),
    ("Make text boxes in a row", "Text steps in a row"),
    ("If boxes in a row", "If steps in a row"),
    ("isn't one Bob has, so", "isn't available here, so"),
    ("Fix the If box.", "Fix the If step."),
    ("was too fancy to copy, so", "can't be copied, so"),
    ("is a service or n8n step Bob doesn't have", "is a service or n8n step that isn't available here"),
    ("Bob reads the page without them", "Here the page is read without them"),
    ("\"Tap me on the shoulder\"", "\"Send notification\""),
    ("\"Post in the Routines chat\"", "\"Post in Routines chat\""),
    (". Bob can't reach that; to tell", ". Routines can't reach that; to tell"),
    ("answered the web call that started it; Bob has no web call to answer", "It answered the web call that started it. There is no web call to answer here."),
    ("Bob's \"Read a file\" already gives the words in a file", "\"Read a file\" already gives the words in a file."),
    ("Bob's \"Read a file\" already reads PDFs", "\"Read a file\" already reads PDFs."),
    ("Bob already gives a page as plain words", "\"Read a web page\" already gives a page as plain words."),
    ("picked parts of a page with CSS selectors; Bob keeps all the page's words", "It picked parts of a page with CSS selectors. Here all the page's words are kept."),
    ("Bob saves text to a file directly", "Text is saved to a file directly."),
    ("Bob passes text along directly", "Text is passed along directly."),
    ("it gathered the items into one; here the data is already one piece of text (inside a For each, add each item to a file instead)", "It gathered the items into one. Here the data is already one piece of text (inside a For each, add each item to a file instead)."),
    ("that Bob's brain box covers differently", "that \"Ask the model\" covers differently"),
    ("; Bob's brain box only works with words", "; \"Ask the model\" only works with words"),
    ("before an \"Ask the brain\" box", "before an \"Ask the model\" step"),
    ("Bob's brain box only answers, so put Bob's tool boxes before it.", "\"Ask the model\" only answers, so put tool steps before it."),
    ("in n8n; Bob does them one after the other.", "in n8n; here they run one after the other."),
    ("in n8n. Bob couldn't put them all in a row, so", "in n8n. They couldn't all be put in a row, so"),
];

fn ours(v: &mut Value) {
    match v {
        Value::String(t) => {
            for (a, b) in WORDS {
                if t.contains(a) {
                    *t = t.replace(a, b);
                }
            }
        }
        Value::Array(l) => l.iter_mut().for_each(ours),
        Value::Object(o) => o.values_mut().for_each(ours),
        _ => {}
    }
}

fn bring(wf: &Value, start: &str) -> Result<(Value, Value), String> {
    n8n_import::import(wf, "rn8n", start, "12/22/2026")
}

#[test]
fn n8n_workflows_come_in_as_bob_brings_them_in() {
    let mut cases: Value = serde_json::from_str(include_str!("golden/n8n-import.json")).unwrap();
    js::normalize(&mut cases);
    let mut bad = Vec::new();
    for c in cases.as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let got = match bring(&c["workflow"], c["start"].as_str().unwrap_or("")) {
            Ok((routine, report)) => json!({ "routine": routine, "report": report }),
            Err(e) => json!({ "error": e }),
        };
        let mut want = if c["error"].is_string() { json!({ "error": c["error"] }) } else { json!({ "routine": c["routine"], "report": c["report"] }) };
        ours(&mut want);
        if got != want {
            let (g, w) = (serde_json::to_string_pretty(&got).unwrap(), serde_json::to_string_pretty(&want).unwrap());
            let at = g.lines().zip(w.lines()).position(|(a, b)| a != b).unwrap_or(0);
            let show = |t: &str| t.lines().skip(at.saturating_sub(3)).take(8).collect::<Vec<_>>().join("\n");
            bad.push(format!("== {name}\n-- here\n{}\n-- Bob\n{}", show(&g), show(&w)));
        }
    }
    assert!(bad.is_empty(), "{} of {} differ:\n{}", bad.len(), cases.as_array().unwrap().len(), bad.join("\n"));
}

/// Nothing Bob says about himself is left in the words.
#[test]
fn the_report_speaks_as_lightsmith() {
    let cases: Value = serde_json::from_str(include_str!("golden/n8n-import.json")).unwrap();
    for c in cases.as_array().unwrap() {
        let Ok((routine, report)) = bring(&c["workflow"], "") else { continue };
        let words = format!("{}{report}", routine["what"]);
        for x in ["Bob", " box", "pink", "brain", "fancy", "e-mail"] {
            assert!(!words.contains(x), "{}: \"{x}\" in {words}", c["name"]);
        }
    }
}

fn wf(nodes: Value, connections: Value) -> Value {
    json!({ "nodes": nodes, "connections": connections })
}
fn to(names: &[&str]) -> Value {
    json!({ "main": [names.iter().map(|n| json!({ "node": n })).collect::<Vec<_>>()] })
}

/// A formula for a value the start doesn't have stays marked (Bob wrote a wire to a pin named "null"), odd rules and
/// tests are skipped (his import failed on them), and a test on a value's length says what it became.
#[test]
fn where_bobs_import_went_wrong() {
    let set = json!({ "name": "T", "type": "n8n-nodes-base.set", "parameters": { "assignments": { "assignments": [{ "name": "a", "value": "={{ $json.x }}" }] } } });
    let go = json!({ "name": "Go", "type": "n8n-nodes-base.manualTrigger" });
    let mail = json!({ "name": "Go", "type": "n8n-nodes-base.emailReadImap" });
    let day = json!({ "name": "Day", "type": "n8n-nodes-base.dateTime" });
    let (r, _) = bring(&wf(json!([mail, day, set]), json!({ "Go": to(&["Day"]), "Day": to(&["T"]) })), "").unwrap();
    let t = r["nodes"].as_array().unwrap().iter().find(|n| n["kind"] == "text").unwrap();
    assert_eq!(t["f"]["text"], "[[n8n: $json.x]]");
    assert!(!routines::check_routine(&r, None, None).unwrap().is_empty());

    let sw = json!({ "name": "S", "type": "n8n-nodes-base.switch", "parameters": { "rules": { "values": [null, { "conditions": { "conditions": [null, { "leftValue": "a", "operator": { "operation": "lengthEquals" }, "rightValue": 3 }] } }] } } });
    let (_, rep) = bring(&wf(json!([go, sw]), json!({ "Go": to(&["S"]) })), "").unwrap();
    assert_eq!(rep["steps"], 1);
    let len = json!({ "name": "L", "type": "n8n-nodes-base.if", "parameters": { "conditions": { "conditions": [{ "leftValue": "a", "operator": { "operation": "lengthEquals" }, "rightValue": 3 }] } } });
    let (_, rep) = bring(&wf(json!([go, len]), json!({ "Go": to(&["L"]) })), "").unwrap();
    assert!(rep["changed"].to_string().contains("became \\\"equals\\\""), "{rep}");
}

/// A file made to be slow (every step joined to the next two, all left out) or huge ends quickly.
#[test]
fn a_tangled_or_huge_file_ends() {
    let mut nodes = vec![json!({ "name": "Go", "type": "n8n-nodes-base.manualTrigger" })];
    let mut conns = serde_json::Map::new();
    conns.insert("Go".into(), to(&["m0", "m1"]));
    for i in 0..300 {
        nodes.push(json!({ "name": format!("m{i}"), "type": "n8n-nodes-base.noOp" }));
        conns.insert(format!("m{i}"), to(&[&format!("m{}", i + 1), &format!("m{}", i + 2)]));
    }
    nodes.push(json!({ "name": "m300", "type": "n8n-nodes-base.set", "parameters": { "assignments": { "assignments": [{ "name": "a", "value": "={{ $json.nope }}" }] } } }));
    let t = std::time::Instant::now();
    bring(&wf(json!(nodes), Value::Object(conns)), "").unwrap();
    assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
    let many: Vec<Value> = (0..5000).map(|i| json!({ "name": format!("n{i}"), "type": "n8n-nodes-base.noOp" })).collect();
    assert!(bring(&wf(json!(many), json!({})), "").unwrap_err().contains("more steps"));
}
