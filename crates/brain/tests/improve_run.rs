//! The self-improvement run against a made-up llama-server that answers a kind of question right only when the guide says the right words.
use lightsmith_brain::improve_run::{doors, Run};
use lightsmith_brain::{improve, improve_lessons, Brain, Call, Home, Machine};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Server {
    /// Chat requests answered, and the slots they asked for.
    chats: AtomicUsize,
    slots: Mutex<Vec<u64>>,
    rewrites: Mutex<Vec<String>>,
    /// Hangs up on every chat, as an engine that died does.
    dead: AtomicBool,
    /// The edit for sums spoils names, until it is mended.
    harm: AtomicBool,
    /// No mend helps.
    lost: AtomicBool,
}

fn serve(s: Arc<Server>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let s = s.clone();
            std::thread::spawn(move || {
                let (mut raw, mut buf) = (Vec::new(), [0u8; 65536]);
                let (head, at) = loop {
                    let n = c.read(&mut buf).unwrap_or(0);
                    if n == 0 { return; }
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") { break (String::from_utf8_lossy(&raw[..i]).to_string(), i + 4); }
                };
                let len: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
                while raw.len() < at + len {
                    let n = c.read(&mut buf).unwrap_or(0);
                    if n == 0 { return; }
                    raw.extend_from_slice(&buf[..n]);
                }
                if head.starts_with("GET /health") {
                    let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}");
                    return;
                }
                if s.dead.load(Ordering::SeqCst) { return; }
                let v: Value = serde_json::from_slice(&raw[at..at + len]).unwrap_or(Value::Null);
                let text = v["messages"].to_string();
                s.chats.fetch_add(1, Ordering::SeqCst);
                s.slots.lock().unwrap().push(v["id_slot"].as_u64().unwrap_or(99));
                // Sums need "write out every sum" in the guide and names need "read twice"; no guide helps with dates.
                let needs = [("sums", "write out every sum"), ("names", "read twice"), ("dates", "nothing at all")].into_iter().find(|(k, _)| text.contains(&format!("{k} number")));
                // Lesson question i is right for the seeds up to i.
                let lesson = text.split("lesson dates number ").nth(1).and_then(|t| t[..1].parse::<u64>().ok());
                let (harm, lost) = (s.harm.load(Ordering::SeqCst), s.lost.load(Ordering::SeqCst));
                let answer = if harm && text.contains("weak point to fix: ") {
                    s.rewrites.lock().unwrap().push(text.clone());
                    if text.contains("weak point to fix: Names") { "ADD: - Names as well as numbers." } else { "ADD: - Numbers only: write out every sum." }
                } else if harm && text.contains("names number") {
                    if text.contains("Numbers only") && (lost || !text.contains("Names as well")) { "Answer: 5" } else { "Answer: 4" }
                } else if let Some(i) = lesson {
                    if v["seed"].as_u64().unwrap_or(9) <= i { "Worked out. Answer: 4" } else { "Answer: 5" }
                } else if text.contains("You are improving a short guide") {
                    let said = if text.contains("weak point to fix: Sums") { "ADD: - For numbers, write out every sum." } else if text.contains("weak point to fix: Names") { "ADD: - Names: read twice what was asked." } else { "ADD: - Look at the calendar." };
                    s.rewrites.lock().unwrap().push(text.clone());
                    said
                } else if needs.is_none_or(|(_, w)| text.contains(w)) { "Answer: 4" } else { "Answer: 5" };
                let ev = |d: Value| format!("data: {d}\n\n");
                let body = ev(json!({ "choices": [{ "delta": { "content": answer }, "finish_reason": null }] })) + &ev(json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }], "timings": { "predicted_n": 7 } })) + "data: [DONE]\n\n";
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}");
            });
        }
    });
    url
}

fn setup(tag: &str, rules: &str, practice: String, hidden: String) -> Home {
    let d = std::env::temp_dir().join(format!("ls-improve-run-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("improve/tests")).unwrap();
    for (f, t) in [("practice.jsonl", practice), ("hidden.jsonl", hidden), ("rules.json", rules.to_string()), ("fixes.json", include_str!("lab/improve-fixes.json").into())] {
        std::fs::write(d.join("improve/tests").join(f), t).unwrap();
    }
    Home { config_file: d.join("config.json"), agent_dir: d.clone(), inn_dir: d.join("inn"), data_dir: d.join("inn/bob") }
}

fn questions(id: &str, kind: &str, n: usize, secret: &str) -> String {
    (0..n).map(|i| json!({ "id": format!("{id}-{kind}-{i:02}"), "skill": "chat", "date": "2026-12-26", "question": format!("{secret}{kind} number {i}: what is 2+2? End with a line: Answer: <number>"), "check": { "kind": "number", "answer": 4 } }).to_string() + "\n").collect()
}

const RULES: &str = include_str!("lab/improve-rules.json");

#[test]
fn a_run_takes_the_worst_weak_point_first_stacks_its_finds_and_never_starts_over() {
    let practice = questions("p", "easy", 4, "") + &questions("p", "names", 5, "") + &questions("p", "sums", 6, "") + &questions("p", "dates", 4, "");
    let hidden = ["sums", "names", "dates", "easy"].map(|k| questions("h", k, 8, "secret ")).concat();
    let home = setup("whole", RULES, practice, hidden);
    let d = home.agent_dir.clone();
    // Question 0 is never right, 4 always, 1 to 3 sometimes; 9 is a practice question. Sums need no lessons.
    let ask = |id: &str, t: &str| json!({ "id": id, "skill": "chat", "date": "2026-12-26", "question": t, "check": { "kind": "number", "answer": 4 } }).to_string() + "\n";
    let mut l: String = (0..5).map(|i| ask(&format!("l-dates-{i:02}"), &format!("lesson dates number {i}, what is 2+2?"))).collect();
    l += &ask("l-dates-09", "Dates number 1: what is 2+2? end with a line: answer <number>");
    l += &questions("l", "sums", 2, "lesson ");
    std::fs::write(d.join("improve/tests/lesson-questions.jsonl"), l).unwrap();
    let cfg = json!({ "models": { "bob": "qwen3.6:27b" } });
    let server = Arc::new(Server::default());
    let url = serve(server.clone());
    let go = || Run::new(&home, cfg.clone(), improve::sets(&home).unwrap(), doors(&url, 3).unwrap(), 16384).go();
    let chats = || server.chats.load(Ordering::SeqCst);

    // An engine that died is no wrong answer: the run fails and nothing is kept.
    server.dead.store(true, Ordering::SeqCst);
    assert!(go().is_err());
    server.dead.store(false, Ordering::SeqCst);
    go().unwrap();
    let record = improve::read(&home, "record.json");
    let points = &record["points"];
    let is = |k: &str| points[k]["state"].as_str().unwrap();
    assert_eq!((is("easy"), is("sums"), is("names"), is("dates")), ("nothing wrong", "found", "found", "needs lessons"), "{record:#}");
    assert!(record["check"]["done"] == true && record["check"]["broken"] == false && record["check"]["easy"] == false);
    // Both finds are in the one version that waits.
    let l = record["proposals"].as_array().unwrap();
    assert_eq!((l.len(), l[0]["steps"].as_array().unwrap().len()), (1, 2));
    let text = l[0]["text"].as_str().unwrap();
    assert!(text.contains("write out every sum") && text.contains("read twice") && points["sums"]["proposal"] == l[0]["id"] && points["names"]["proposal"] == l[0]["id"]);
    // Three tries for the one nothing helps; the edit written again and again is tested once.
    assert_eq!(points["dates"]["tried"].as_array().unwrap().len(), 3);
    assert!(points["dates"]["tried"][0]["result"].as_str().unwrap().starts_with("Quick try") && points["dates"]["tried"][1]["result"].as_str().unwrap().contains("tried before"));
    // Each find keeps its own text, and the whole is compared with the version in use.
    assert!(l[0]["steps"][0]["text"] != l[0]["steps"][1]["text"] && l[0]["steps"][1]["text"] == l[0]["text"]);
    // The numbers of the hidden test are for the person: in a file of their own, and on the page.
    let told = improve::read(&home, "hidden-results.json");
    let sums = &told[l[0]["steps"].as_array().unwrap().iter().find(|s| s["k"] == "sums").unwrap()["change"].as_str().unwrap()];
    assert_eq!((&sums["tier"], &sums["checks"][0]["is"]["fixed"], sums["checks"].as_array().unwrap().len()), (&json!("active"), &json!(8), 5), "{sums:#}");
    assert!(told["skills"]["tier"].is_string());
    let ids = |f: &str| {
        let mut l: Vec<String> = improve_lessons::read(&home, f).iter().map(|l| l["id"].as_str().unwrap().to_string()).collect();
        l.sort();
        l
    };
    assert_eq!((ids("lessons.jsonl"), ids("needs-teacher.jsonl")), (vec!["l-dates-01".into(), "l-dates-02".into(), "l-dates-03".into()], vec!["l-dates-00".to_string()]), "{}", record["lessons"]);
    let one = improve_lessons::read(&home, "lessons.jsonl").into_iter().find(|l| l["id"] == "l-dates-02").unwrap();
    let m = one["messages"].as_array().unwrap();
    assert!(one["right"] == "2 of 4" && m[0]["role"] == "system" && m.last().unwrap()["content"] == "Worked out. Answer: 4" && !one["tools"].as_array().unwrap().is_empty(), "{one:#}");
    let mut slots = server.slots.lock().unwrap().clone();
    slots.sort();
    slots.dedup();
    assert_eq!(slots, [0, 1, 2], "several at once, each in its own slot");
    // Nothing of the hidden test but its outcome, anywhere.
    assert!(server.rewrites.lock().unwrap().iter().all(|t| t.contains(" number ") && !t.contains("lesson dates") && !t.contains("secret")));
    let work: Vec<_> = std::fs::read_dir(d.join("improve/work")).unwrap().flatten().collect();
    assert!(work.iter().all(|e| !std::fs::read_to_string(e.path()).unwrap().contains("secret")) && !told.to_string().contains("secret"));
    assert!(record["hiddenUses"].as_object().unwrap().values().all(|n| n == 3) && !record.to_string().contains("h-sums"));
    assert!(!d.join("skills").exists(), "the run itself puts nothing in use");

    // The app's side: the queue is a lesson set in the Lab, and what the person takes out leaves it.
    std::fs::write(&home.config_file, json!({ "models": { "bob": "qwen3.6:27b" }, "lab": { "dir": d.join("lab") } }).to_string()).unwrap();
    let b = Brain::with_machine(home.clone(), Machine::test());
    improve::tick(&b);
    let set = lightsmith_brain::lab::lesson_sets(&b.cfg());
    assert!(set.len() == 1 && set[0]["id"] == "self-improvement" && set[0]["count"] == 3, "{set:?}");
    let post = |f: fn(&Brain, &Call) -> lightsmith_brain::Reply, v: Value| f(&b, &Call { method: "POST".into(), body: Some(v), local: true, ..Default::default() }).body;
    assert_eq!(post(improve::post_skill, json!({ "lesson": "l-dates-02" }))["ok"], true);
    assert_eq!((lightsmith_brain::lab::lesson_sets(&b.cfg())[0]["count"].as_u64(), improve::get_improve(&b, &Call::default()).body["lessons"].as_array().unwrap().len()), (Some(2), 2));
    // Each win goes in by itself with the next new chat, as a version of its own, and the first can be undone alone.
    improve::go_live(&home);
    assert_eq!(improve::skill_file(&home, "chat").unwrap(), text);
    let told = improve::get_improve(&b, &Call::default()).body["history"].clone();
    assert!(told.as_array().unwrap().len() == 2 && told[0]["better"].as_str().unwrap().contains("Fixed 8") && !told.to_string().contains("secret"), "{told:#}");
    assert_eq!(post(improve::post_skill, json!({ "skill": "chat", "version": 1, "only": true }))["ok"], true);
    let live = improve::skill_file(&home, "chat").unwrap();
    assert!(live.contains("read twice") != live.contains("write out every sum"), "{live}");
    let _ = std::fs::remove_dir_all(d.join("skills"));
    let _ = std::fs::remove_file(d.join("improve/choices.json"));

    // The next run has nothing to do again.
    let n = chats();
    go().unwrap();
    assert_eq!(chats(), n);

    // Something changed: the scores are measured again and, being no worse, nothing opens again.
    let mut r = record.clone();
    for k in ["easy", "sums", "names", "dates"] {
        r["points"][k]["for"] = json!("another app");
    }
    improve::write(&home, "record.json", &r).unwrap();
    let edits = server.rewrites.lock().unwrap().len();
    go().unwrap();
    assert!(chats() - n <= 38 && server.rewrites.lock().unwrap().len() == edits, "each score once at most, on the newest version");
    assert_eq!(improve::read(&home, "record.json")["points"]["dates"]["state"], "needs lessons");
    // One that got worse does, and takes edits it hasn't tried.
    r["points"]["dates"]["right"] = json!(8);
    improve::write(&home, "record.json", &r).unwrap();
    go().unwrap();
    assert_eq!(improve::read(&home, "record.json")["points"]["dates"]["tried"].as_array().unwrap().len(), 6);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_stopped_run_carries_on_where_it_was() {
    let home = setup("stop", RULES, questions("p", "sums", 6, ""), questions("h", "sums", 8, "secret "));
    let cfg = json!({ "models": { "bob": "qwen3.6:27b" } });
    let server = Arc::new(Server::default());
    let url = serve(server.clone());
    let go = || Run::new(&home, cfg.clone(), improve::sets(&home).unwrap(), doors(&url, 3).unwrap(), 16384).go();
    go().unwrap();
    // The app twice and skills off over 6 practice questions, 2 rounds; skills off and on over 8 hidden ones, 4 rounds; the
    // new text over practice, then over the hidden ones, where 2 rounds are enough; one edit. The old text isn't asked again.
    let n = server.chats.load(Ordering::SeqCst);
    assert_eq!(n, 3 * 12 + 2 * 32 + 12 + 16 + 1);
    // Stopped right after the quick try, with a line cut short: only the cut answers are asked again.
    let mut r = improve::read(&home, "record.json");
    let p = r["proposals"][0].clone();
    r["proposals"] = json!([]);
    let was = improve::skill_file(&home, "chat").unwrap();
    r["points"]["sums"] = json!({ "skill": "chat", "state": "open", "tried": [], "since": 0, "right": 0, "asked": 12, "trying": { "edit": p["steps"][0]["edit"], "text": p["text"], "from": improve::key(&[was.trim()]) } });
    improve::write(&home, "record.json", &r).unwrap();
    for e in std::fs::read_dir(home.agent_dir.join("improve/work")).unwrap().flatten() {
        let t = std::fs::read_to_string(e.path()).unwrap();
        std::fs::write(e.path(), &t[..t.len() - 5]).unwrap();
    }
    go().unwrap();
    let again = server.chats.load(Ordering::SeqCst) - n;
    assert!((1..=4).contains(&again), "{again}: a cut answer of each text and test, no new edit");
    assert_eq!(server.rewrites.lock().unwrap().len(), 1);
    assert_eq!(improve::read(&home, "record.json")["points"]["sums"]["state"], "found");
    let _ = std::fs::remove_dir_all(&home.agent_dir);
}

/// A home whose first checks are done, with the chat's guide and one weak point as given.
fn later(tag: &str, guide: &str, point: Value) -> (Home, Value) {
    let home = setup(tag, RULES, questions("p", "sums", 6, ""), questions("h", "sums", 8, "secret "));
    let cfg = json!({ "models": { "bob": "qwen3.6:27b" } });
    std::fs::create_dir_all(home.agent_dir.join("skills")).unwrap();
    std::fs::write(home.agent_dir.join("skills/chat.md"), guide).unwrap();
    let (sets, id) = (improve::sets(&home).unwrap(), improve::model_id(&cfg));
    let mut point = point;
    point["for"] = json!(improve::checks(&id, &sets));
    improve::write(&home, "record.json", &json!({ "check": { "key": improve::check_key(&id, &sets), "done": true }, "points": { "sums": point }, "proposals": [] })).unwrap();
    (home, cfg)
}
fn guide(lines: &[&str]) -> String {
    format!("---\nname: chat\ntitle: Chat\ndescription: How to answer.\njob: bob\n---\n- Say what you know and what you don't.\n- Keep answers short, and plain enough to read once.\n{}\n", lines.join("\n"))
}

#[test]
fn a_promising_edit_is_tested_again_on_new_questions_and_made_again_when_the_version_moved_on() {
    let (was, file) = (guide(&["- Be kind."]), guide(&["- Be kind.", "- For numbers, write out every sum."]));
    for (tag, live) in [("again", was.clone()), ("moved", guide(&["- Be kind.", "- Count twice."]))] {
        let edit = json!({ "edit": "Added: sums", "text": improve::key(&[file.trim()]), "tier": "promising", "met": ["an older set"], "was": was, "file": file, "practice": {}, "result": "Passed practice. Hidden test: promising." });
        let (home, cfg) = later(tag, &live, json!({ "skill": "chat", "state": "needs lessons", "right": 0, "asked": 12, "since": 0, "tried": [edit, { "edit": "b" }, { "edit": "c" }] }));
        let server = Arc::new(Server::default());
        let url = serve(server.clone());
        Run::new(&home, cfg, improve::sets(&home).unwrap(), doors(&url, 3).unwrap(), 16384).go().unwrap();
        let r = improve::read(&home, "record.json");
        assert_eq!((&r["points"]["sums"]["state"], server.rewrites.lock().unwrap().len()), (&json!("found"), 0), "{tag}: {r:#}");
        let text = r["proposals"][0]["text"].as_str().unwrap();
        assert!(text.contains("write out every sum") && text.contains("Count twice") == (tag == "moved"), "{text}");
        assert_eq!(r["points"]["sums"]["tried"][0]["tier"], if tag == "moved" { "made again" } else { "active" });
        let _ = std::fs::remove_dir_all(&home.agent_dir);
    }
}

#[test]
fn a_look_back_takes_kept_changes_back_when_together_they_did_harm() {
    let (good, bad) = (guide(&["- For numbers, write out every sum."]), guide(&["- Guess quickly."]));
    let (home, cfg) = later("back", &good, json!({ "skill": "chat", "state": "found", "proposal": "a", "right": 0, "asked": 12, "since": 0, "tried": [{ "edit": "x", "text": improve::key(&[bad.trim()]), "tier": "active" }] }));
    let mut r = improve::read(&home, "record.json");
    r["proposals"] = json!([{ "id": "a", "rules": 4, "skill": "chat", "title": "Chat", "was": good, "text": bad, "steps": [{ "k": "sums", "point": "Sums", "edit": "x", "practice": {}, "text": bad }] }]);
    r["line"] = json!({ "chat": { "proven": good, "now": bad.trim(), "new": 3, "kept": [{ "k": "sums", "text": improve::key(&[bad.trim()]) }] } });
    improve::write(&home, "record.json", &r).unwrap();
    let server = Arc::new(Server::default());
    let url = serve(server.clone());
    Run::new(&home, cfg, improve::sets(&home).unwrap(), doors(&url, 3).unwrap(), 16384).go().unwrap();
    let r = improve::read(&home, "record.json");
    let p = &r["points"]["sums"];
    assert_eq!((r["proposals"].as_array().unwrap().len(), &p["tried"][0]["tier"], &p["state"]), (0, &json!("taken back"), &json!("nothing wrong")), "{r:#}");
    assert!(r["line"]["chat"].is_null() && improve::skill_file(&home, "chat").unwrap() == good);
    let _ = std::fs::remove_dir_all(&home.agent_dir);
}

#[test]
fn an_edit_that_wins_but_hurts_another_kind_gets_its_fix_named_and_is_mended_once() {
    for lost in [false, true] {
        let (practice, hidden) = (["sums", "names"].map(|k| questions("p", k, 6, "")).concat(), ["sums", "names"].map(|k| questions("h", k, 8, "secret ")).concat());
        let home = setup(&format!("held{lost}"), RULES, practice, hidden);
        let cfg = json!({ "models": { "bob": "qwen3.6:27b" } });
        let server = Arc::new(Server::default());
        server.harm.store(true, Ordering::SeqCst);
        server.lost.store(lost, Ordering::SeqCst);
        let url = serve(server.clone());
        Run::new(&home, cfg.clone(), improve::sets(&home).unwrap(), doors(&url, 3).unwrap(), 16384).go().unwrap();
        let r = improve::read(&home, "record.json");
        let (point, held) = (&r["points"]["sums"], &r["points"]["sums"]["tried"][0]);
        let n = &held["needs"];
        // All six practice names broke, and come back with the older text.
        assert_eq!((&n["hurt"][0], &n["broken"], &n["again"], &n["trials"]["skill edit"], &n["said"][0]), (&json!("names"), &json!(6), &json!(0), &json!(1), &json!("skill edit")), "{r:#}");
        assert_eq!(n["signs"], json!({ "clean but wrong": 6 }));
        if lost {
            assert_eq!((&held["tier"], &n["label"], &n["failed"], r["proposals"].as_array().map_or(0, Vec::len)), (&json!("uncertain"), &Value::Null, &json!(["skill edit"]), 0), "{r:#}");
            assert_eq!(point["state"], "needs lessons");
        } else {
            assert_eq!((&held["tier"], &n["how"], &n["worked"], &point["state"]), (&json!("mended"), &json!("shown"), &json!("skill edit"), &json!("found")), "{r:#}");
            assert_eq!(held["result"], "Passed practice. Hidden test: it won, but it hurt: Names. It needs a skill edit (shown by a trial: it brought back 100% of 6 broken answers, against 0% by asking again).");
            let text = r["proposals"][0]["text"].as_str().unwrap();
            assert!(text.contains("Numbers only") && text.contains("Names as well"), "{text}");
            assert_eq!(r["kept"]["chat"].as_array().unwrap().len(), 2, "the first version and the one kept");
            // Another model starts afresh, from the text in use.
            assert_eq!(r["kept"]["chat"][0]["model"], improve::model_id(&cfg));
            let mut old = r.clone();
            old["kept"]["chat"][0] = json!({ "text": "old", "model": "another" });
            old["points"]["sums"]["state"] = json!("open");
            improve::write(&home, "record.json", &old).unwrap();
            Run::new(&home, cfg.clone(), improve::sets(&home).unwrap(), doors(&url, 3).unwrap(), 16384).go().unwrap();
            let l = improve::read(&home, "record.json")["kept"]["chat"].clone();
            assert!(l.as_array().unwrap().len() == 1 && l[0]["text"] == json!(improve::skill_file(&home, "chat").unwrap()), "{l:#}");
            let b = Brain::with_machine(home.clone(), Machine::test());
            std::fs::write(&home.config_file, cfg.to_string()).unwrap();
            assert!(improve::get_improve(&b, &Call::default()).body["beside"].as_str().unwrap().ends_with("The first fix named for a held change was right in 1 of 1."));
        }
        assert!(server.rewrites.lock().unwrap().iter().all(|t| !t.contains("secret")) && !r.to_string().contains("secret"));
        let _ = std::fs::remove_dir_all(&home.agent_dir);
    }
}
