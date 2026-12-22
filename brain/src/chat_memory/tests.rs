// The parts the parity test can't compare with Node, because they carry a random id or today's date: Try from here
// (chat-<time>), Save as a test (a hash of the question and the time), Bring in chats (a token), and the digest.
// tests/cases.json home "chat-memory" covers the rest against Bob's own brain.

use super::chats::{bring_in, case_for, conversations_of, try_from_here};
use super::memory::{forget_line, line_key, make_digest, Week};
use crate::{Brain, Call, Home};
use serde_json::{json, Value};
use std::path::PathBuf;

fn home(tag: &str, settings: Value) -> (Brain, PathBuf) {
    let root = std::env::temp_dir().join(format!("ls-chat-memory-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bob = root.join("inn/bob");
    std::fs::create_dir_all(bob.join("sessions")).unwrap();
    std::fs::write(bob.join("settings.json"), settings.to_string()).unwrap();
    (Brain::with_machine(Home::new(root.join("config.json"), Some(root.clone()), &Value::Null), crate::Machine::test()), root)
}

fn chat() -> Value {
    json!([
        { "role": "user", "content": "Plan the garden", "id": "u1", "at": 1000, "chatTitle": "Garden" },
        { "role": "assistant", "content": "", "tool_calls": [{ "function": { "name": "read_file", "arguments": "{\"path\":\"plan.txt\"}" } }], "id": "t1", "at": 1001 },
        { "role": "tool", "tool_name": "read_file", "content": "beds: 3" },
        { "role": "system", "content": "a nudge", "hidden": true },
        { "role": "assistant", "content": "Three beds: peas, beans, lettuce.", "id": "a1", "at": 1002, "versions": [1], "images": [2] },
        { "role": "user", "content": "And flowers?", "id": "u2", "at": 2000 },
        { "role": "assistant", "content": "Marigolds at the edges.", "id": "a2", "at": 2001, "steps": [{ "tool": "web_search", "ok": true }, { "tool": "read_file", "ok": false }] }
    ])
}

#[test]
fn try_from_here_copies_up_to_the_message_and_keeps_the_original() {
    let (b, root) = home("try", json!({ "tryFromHere": true }));
    let s = root.join("inn/bob/sessions");
    std::fs::write(s.join("main.json"), chat().to_string()).unwrap();
    std::fs::write(s.join("main.older.json"), json!([{ "role": "user", "content": "older", "id": "o1", "at": 10 }]).to_string()).unwrap();
    std::fs::write(s.join("main.summary.json"), json!({ "summary": "We talked." }).to_string()).unwrap();
    std::fs::write(s.join("main.pins.json"), json!([{ "id": "a1" }, { "id": "a2" }]).to_string()).unwrap();
    // Bob's answer: the copy ends with it, its versions and pictures dropped, the pins up to it kept.
    let r = try_from_here(&b, "main", "a1", 1_700_000_000_000.0).unwrap();
    assert_eq!(r, json!({ "id": "chat-1700000000000", "text": "", "empty": false }));
    let copy: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(s.join("chat-1700000000000.json")).unwrap()).unwrap();
    assert_eq!(copy.len(), 5);
    assert!(copy[4].get("versions").is_none() && copy[4].get("images").is_none());
    assert_eq!(copy[0]["chatTitle"], "Garden");
    assert!(s.join("chat-1700000000000.older.json").exists() && s.join("chat-1700000000000.summary.json").exists());
    assert_eq!(std::fs::read_to_string(s.join("chat-1700000000000.pins.json")).unwrap(), "[\n {\n  \"id\": \"a1\"\n }\n]");
    // One of yours: the copy stops before it, and its words wait in the box.
    let r = try_from_here(&b, "main", "u2", 1_700_000_000_001.0).unwrap();
    assert_eq!(r["text"], "And flowers?");
    assert_eq!(serde_json::from_str::<Vec<Value>>(&std::fs::read_to_string(s.join("chat-1700000000001.json")).unwrap()).unwrap().len(), 5);
    // The original is as it was.
    assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(s.join("main.json")).unwrap()).unwrap(), chat());
    assert!(try_from_here(&b, "main", "gone", 1.0).is_err(), "a message no longer in the chat");
    // A chat with no title message gets one naming where it came from.
    std::fs::write(s.join("plain.json"), json!([{ "role": "user", "content": "hello there", "id": "p1" }, { "role": "assistant", "content": "hi", "id": "p2" }]).to_string()).unwrap();
    try_from_here(&b, "plain", "p2", 5.0).unwrap();
    let copy: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(s.join("chat-5.json")).unwrap()).unwrap();
    assert_eq!(copy[0]["chatTitle"], "hello there (tried from here)");
    // Through the route: off by default, and a guest chat can't be copied.
    let (off, _) = home("try-off", json!({}));
    assert_eq!(super::chats::post_try(&off, &Call::post("/api/chat/try", json!({ "sessionId": "main", "id": "a1" }))).status, 409);
    assert_eq!(super::chats::post_try(&b, &Call::post("/api/chat/try", json!({ "sessionId": "guest-x1", "id": "a1" }))).status, 400);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_test_case_keeps_the_question_the_tools_and_the_tape() {
    let list: Vec<Value> = chat().as_array().unwrap().clone();
    let c = case_for(&list, "a1", "it guessed", 1_700_000_000_000.0).unwrap();
    assert_eq!(c["job"], "mine");
    assert_eq!(c["id"], json!(crate::hash::sha1_hex(b"Plan the garden\n1700000000000")[..12].to_string()));
    assert_eq!(c["need"], json!(["read_file"]));
    assert_eq!(c["used"], json!(["read_file"]));
    assert_eq!(c["answer"], "Three beds: peas, beans, lettuce.");
    assert_eq!(c["why"], "it guessed");
    assert_eq!(
        c["tape"],
        json!({ "ask": "Plan the garden", "replies": [{ "content": "", "calls": [{ "name": "read_file", "args": { "path": "plan.txt" } }] }, { "content": "Three beds: peas, beans, lettuce.", "calls": [] }], "results": [{ "name": "read_file", "text": "beds: 3" }], "answer": "Three beds: peas, beans, lettuce." })
    );
    // With steps, need is the tools that worked and used every step.
    let c = case_for(&list, "a2", "", 1.0).unwrap();
    assert_eq!(c["need"], json!(["web_search"]));
    assert_eq!(c["used"], json!(["web_search", "read_file"]));
    assert!(case_for(&list, "u1", "", 1.0).is_none(), "only Bob's answers");
    // Through the route: saved in my-tests.jsonl, one a line, the id's last word taking the answer.
    let (b, root) = home("save-test", json!({}));
    std::fs::write(root.join("inn/bob/sessions/main.json"), chat().to_string()).unwrap();
    let r = super::chats::post_save_test(&b, &Call::post("/api/chat/save-test", json!({ "sessionId": "main", "id": "t1 a1" })));
    assert_eq!(r.body, json!({ "ok": true, "count": 1 }));
    let r = super::chats::post_save_test(&b, &Call::post("/api/chat/save-test", json!({ "sessionId": "main", "id": "a2" })));
    assert_eq!(r.body["count"], 2);
    let text = std::fs::read_to_string(root.join("inn/bob/my-tests.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 2);
    assert!(text.ends_with('\n'));
    let mut far = Call::post("/api/chat/save-test", json!({ "sessionId": "main", "id": "a2" }));
    far.local = false;
    assert_eq!(super::chats::post_save_test(&b, &far).status, 403);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn chats_are_looked_at_then_brought_in_once() {
    let (b, root) = home("bring-in", json!({ "chatFiles": true }));
    let m = &b.machine;
    let many: Vec<Value> = (0..45).map(|i| json!({ "role": if i % 2 == 0 { "user" } else { "assistant" }, "content": format!("line {i}"), "at": 1_600_000_000_000i64 + i })).collect();
    let file = json!([{ "uuid": "c-1", "name": "Long talk", "created_at": "2024-05-01T12:00:00Z", "chat_messages": many.iter().map(|x| json!({ "sender": if x["role"] == "user" { "human" } else { "assistant" }, "text": x["content"] })).collect::<Vec<_>>() }]);
    let convs = conversations_of(m, &file.to_string(), "conversations.json").unwrap();
    assert_eq!(convs[0].source, "claude");
    assert_eq!(convs[0].at, 1_714_564_800_000.0);
    assert_eq!(convs[0].turns.len(), 45);
    // The look route holds the file; bring-in keeps the picks, the newest 40 as the recent part.
    let mut look = Call::post_raw("/api/chats/look", "application/json", file.to_string().into_bytes());
    look.file_name = "conversations.json".into();
    let r = super::chats::post_look(&b, &look);
    assert_eq!(r.body["ok"], true);
    let token = r.body["token"].as_str().unwrap().to_string();
    let id = r.body["chats"][0]["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("in-claude-"));
    assert_eq!(super::chats::post_bring_in(&b, &Call::post("/api/chats/bring-in", json!({ "token": "wrong", "picks": [0] }))).status, 409);
    let r = super::chats::post_bring_in(&b, &Call::post("/api/chats/bring-in", json!({ "token": token, "picks": [0, 7] })));
    assert_eq!(r.body, json!({ "ok": true, "done": [{ "id": id, "title": "Long talk", "messages": 45 }], "skipped": [] }));
    let s = root.join("inn/bob/sessions");
    let recent: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(s.join(format!("{id}.json"))).unwrap()).unwrap();
    let older: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(s.join(format!("{id}.older.json"))).unwrap()).unwrap();
    assert_eq!((recent.len(), older.len()), (40, 5));
    assert_eq!(older[0]["chatTitle"], "Long talk");
    assert_eq!(older[0]["from"], "claude");
    // The token is used up; a second bring-in of the same conversation is skipped.
    assert_eq!(super::chats::post_bring_in(&b, &Call::post("/api/chats/bring-in", json!({ "token": token, "picks": [0] }))).status, 409);
    let (_, skipped) = bring_in(&b, &convs, &[0], 1.0);
    assert_eq!(skipped, vec![json!(id)]);
    // A chat Bob saved as Markdown comes back with its times.
    let md = "# Garden\n\n_Saved from Bob._\n\n---\n\n### You · 2026-01-02 09:30\n\nWhat grows fast?\n\n---\n\n### Bob · 2026-01-02 09:31\n\nRadishes.\n";
    let c = conversations_of(m, md, "chat.md").unwrap();
    assert_eq!((c[0].title.as_str(), c[0].turns.len()), ("Garden", 2));
    assert_eq!(c[0].turns[1].2, "Radishes.");
    assert!(c[0].turns[0].1 > 0.0);
    assert!(conversations_of(m, "just some words", "a.txt").is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_digest_gathers_one_week() {
    let memory = "# Memory\n- Tabby likes fish (2026-12-15)\n- Old fact (2026-11-01)\n";
    let w = Week {
        sunday: "2026-12-20",
        chats: vec![("Garden".into(), "2026-12-19".into()), ("(empty chat)".into(), "2026-12-19".into()), ("Taxes".into(), "2026-12-14".into()), ("Garden".into(), "2026-12-18".into()), ("Last year".into(), "2025-12-19".into())],
        log: vec!["- 2026-12-16 08:00 | reminder | Call the vet".into(), "- 2026-12-01 08:00 | reminder | Too early".into()],
        notes: vec!["2026-12-17 10:00 · The printer is low on ink (noticed by Bob)".into(), "2026-12-17 a note of yours".into()],
        memory,
    };
    let (title, counts, text) = make_digest(&w);
    assert_eq!(title, "Week of 2026-12-14 to 2026-12-20");
    assert_eq!(counts, json!({ "chats": 2, "reminders": 1, "noticed": 2 }));
    assert_eq!(text, "# Week of 2026-12-14 to 2026-12-20\n\n## Chats (2)\n- Garden\n- Taxes\n\n## Reminders that went off (1)\n- Call the vet\n\n## Things I noticed (2)\n- The printer is low on ink\n- Remembered: Tabby likes fish\n");
    let empty = Week { sunday: "2026-12-20", chats: vec![], log: vec![], notes: vec![], memory: "" };
    assert!(make_digest(&empty).2.contains("- None this week.\n\n## Reminders that went off (0)\n- None.\n\n## Things I noticed (0)\n- Nothing new.\n"));
    // Through the route: written to inn/digests by the Sunday of this week.
    let (b, root) = home("digest", json!({ "weeklyDigest": true }));
    let r = super::memory::post_digest_now(&b, &Call::post("/api/digest/now", json!({})));
    assert_eq!(r.body["ok"], true);
    assert_eq!(r.body["on"], true);
    let file = r.body["file"].as_str().unwrap();
    assert!(file.contains("digest-") && std::path::Path::new(file).exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn forgetting_takes_out_every_line_with_the_key() {
    let text = "# Memory\n- Tabby is a cat. [from: main]\n-   Tabby is a cat.\n- Something else\n";
    let key = line_key("- Tabby is a cat.");
    let (kept, n) = forget_line(text, &key);
    assert_eq!(n, 2);
    assert_eq!(kept, "# Memory\n- Something else\n");
    assert_eq!(forget_line(text, "nope"), (text.to_string(), 0));
}

/// Digest.check: due from Sunday 9 AM to the end of Tuesday, once for each Sunday.
#[test]
fn the_sunday_digest_is_due_once_from_sunday_morning_to_tuesday() {
    use super::memory::due_sunday;
    let due = |date: &str, hour: u32, last: &str| due_sunday(date, hour, last);
    assert_eq!(due("2026-03-15", 8, ""), None, "Sunday before 9");
    assert_eq!(due("2026-03-15", 9, "").as_deref(), Some("2026-03-15"));
    assert_eq!(due("2026-03-17", 23, "2026-03-08").as_deref(), Some("2026-03-15"), "the computer was off on Sunday");
    assert_eq!(due("2026-03-18", 9, ""), None, "Wednesday is too late");
    assert_eq!(due("2026-03-16", 12, "2026-03-15"), None, "made already");
}
