// The chat page against a fake brain: a small HTTP server on a free port of 127.0.0.1 that answers the same calls as
// Bob's brain (/api/settings, /api/chats, /api/history, /api/chat, /api/approve, /api/stop, /api/refs) and plays a
// scripted reply on /api/events. The page runs as it does in the window: events and replies are pumped into it and
// every frame is drawn (headless), so the drawing code runs too. Nothing real is touched.
//
// LIGHTSMITH_SHOT_DIR=dir also writes pictures of the page (chat-dark.png, chat-light.png) drawn on the CPU.
use lightsmith_page_chat::model::{Effort, Item, MenuAct};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

mod common;
use common::Window;

#[derive(Default)]
struct Seen { posts: Vec<(String, Value)>, upload_bytes: usize, upload_name: String }

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64 }

struct Fake { port: u16, seen: Arc<Mutex<Seen>>, push: Sender<Value> }

fn reply(s: &mut TcpStream, code: u16, body: &Value) {
    let b = body.to_string();
    let _ = write!(s, "HTTP/1.1 {} OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", code, b.len(), b);
}

fn history() -> Value {
    json!([
        { "role": "user", "content": "Summarise the build log", "at": 1000 },
        { "role": "assistant", "content": "Reading the log first.", "step": true, "at": 2000 },
        { "role": "assistant", "content": "The build failed on a **missing import** in `main.rs`.\n\n- Add `use std::io;`\n- Run the build again", "at": 9000,
          "steps": [{ "what": "Read build.log", "ok": true, "ms": 420, "chars": 5120 }] }
    ])
}

fn start() -> Fake { start_with(false) }

/// `many`: three old chats more, and no company heads or running jobs.
fn start_with(many: bool) -> Fake {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let (push, events) = channel::<Value>();
    let events = Arc::new(Mutex::new(events));
    // The saved chat "main": what the brain keeps, so a reload after a turn shows it with its message ids.
    let hist: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(history().as_array().unwrap().clone()));
    let gone: Arc<Mutex<Vec<Value>>> = Default::default();
    let cards = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (seen2, push2) = (seen.clone(), push.clone());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let (seen, push, events, hist, cards, gone) = (seen2.clone(), push2.clone(), events.clone(), hist.clone(), cards.clone(), gone.clone());
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                if r.read_line(&mut first).is_err() { return; }
                let mut len = 0usize;
                let mut bob = false;
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).is_err() || h.trim().is_empty() { break; }
                    let lower = h.to_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") { len = v.trim().parse().unwrap_or(0); }
                    if lower.starts_with("x-bob: 1") { bob = true; }
                }
                let mut body = vec![0u8; len];
                let _ = r.read_exact(&mut body);
                let mut parts = first.split_whitespace();
                let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                let path = target.split('?').next().unwrap_or("");
                if method == "POST" && !bob { return reply(&mut s, 403, &json!({ "error": "missing header" })); }
                match (method, path) {
                    ("GET", "/api/settings") => reply(&mut s, 200, &json!({ "thinkBubble": true, "soloEffort": true, "statusJokes": true })),
                    ("GET", "/api/harness") => reply(&mut s, 200, &json!({ "guestChat": true })),
                    ("GET", "/api/chats") => {
                        let mut chats = vec![
                            json!({ "id": "chat-2", "title": "Fix the build", "messages": 3, "lastTouched": now_ms() - 3_600_000, "pinned": false }),
                            json!({ "id": "main", "title": "Everyday questions", "messages": 12, "lastTouched": now_ms() - 2 * 86_400_000, "pinned": true })];
                        if many { for (i, t) in ["Old notes", "Trip ideas", "Printer trouble"].iter().enumerate() {
                            chats.push(json!({ "id": format!("old-{i}"), "title": t, "messages": 5, "lastTouched": now_ms() - (20 + i as u64) * 86_400_000, "pinned": false }));
                        } }
                        chats.retain(|c| !gone.lock().unwrap().contains(&c["id"]));
                        reply(&mut s, 200, &json!({ "chats": chats }))
                    }
                    ("GET", "/api/history") => reply(&mut s, 200, &if target.contains("session=main") { Value::Array(hist.lock().unwrap().clone()) } else { json!([]) }),
                    ("GET", "/api/chat-heads") if many => reply(&mut s, 200, &json!({ "heads": [], "services": [], "mine": [] })),
                    ("GET", "/api/chat-heads") => reply(&mut s, 200, &json!({
                        "heads": [
                            { "id": "claude", "name": "Claude", "service": "claude", "what": "Anthropic's model.", "model": "claude-opus-5-6", "session": "head-claude", "on": true, "ready": true, "busy": true },
                            { "id": "openai", "name": "OpenAI", "service": "openai", "what": "OpenAI's model.", "model": "gpt-6.2-sol", "session": "head-openai", "on": true, "ready": false, "busy": false },
                            { "id": "neon", "name": "Gemini Neon", "service": "gemini", "what": "", "model": "gemini-4-neon", "session": "head-neon", "on": false, "ready": false, "busy": false } ],
                        "services": [{ "id": "claude", "spent": 1.5, "limit": 20 }],
                        "mine": [{ "id": "chat-2", "title": "Fix the build", "busy": true }, { "id": "main", "title": "Everyday questions", "busy": false }] })),
                    ("GET", "/api/chat-hat") => reply(&mut s, 200, &json!({ "hat": "", "canWear": true, "choices": [{ "id": "", "label": "Automatic" }, { "id": "tinker", "label": "Coding" }] })),
                    ("GET", "/api/turn-changes") => reply(&mut s, 200, &json!({ "asks": if target.contains("session=main") { json!(["u-1"]) } else { json!([]) } })),
                    ("GET", "/api/events") => {
                        let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n");
                        let _ = write!(s, "data: {}\n\n", json!({ "type": "status", "state": "idle", "label": "Example 35B" }));
                        let rx = events.lock().unwrap();
                        while let Ok(ev) = rx.recv() { if write!(s, "data: {}\n\n", ev).is_err() { return; } let _ = s.flush(); }
                    }
                    ("POST", "/api/transcribe") => {
                        seen.lock().unwrap().upload_bytes = body.len();
                        reply(&mut s, 200, &json!({ "text": "What time is it" }));
                    }
                    ("POST", "/api/refs") => {
                        let mut g = seen.lock().unwrap();
                        g.upload_bytes = body.len();
                        g.upload_name = target.split("name=").nth(1).unwrap_or("").to_string();
                        reply(&mut s, 200, &json!({ "id": "0a1b2c3d", "name": "shot", "kind": "chat" }));
                    }
                    ("POST", p) => {
                        let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                        seen.lock().unwrap().posts.push((p.to_string(), v.clone()));
                        let sid = v["sessionId"].as_str().unwrap_or("main").to_string();
                        match p {
                            "/api/chat" => {
                                let card = format!("card-{}", cards.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1);
                                reply(&mut s, 200, &json!({ "jobId": "j1", "ahead": 0 }));
                                if sid == "main" && v.get("redo").is_none() { hist.lock().unwrap().push(json!({ "role": "user", "id": "u-1", "content": v["text"] })); }
                                for ev in [
                                    json!({ "type": "start", "sessionId": sid, "turnId": "t1" }),
                                    json!({ "type": "token", "sessionId": sid, "turnId": "t1", "text": "I'll check the folder first." }),
                                    json!({ "type": "tool", "sessionId": sid, "turnId": "t1", "name": "list_files", "summary": "Listed 14 files in src" }),
                                    json!({ "type": "approval", "sessionId": sid, "turnId": "t1", "id": card, "text": "Run cargo build", "command": "cargo build --release", "cwd": "C:/work/app", "allowAll": true }),
                                ] { let _ = push.send(ev); }
                            }
                            "/api/approve" => {
                                reply(&mut s, 200, &json!({ "ok": true }));
                                for ev in [
                                    json!({ "type": "approval-result", "id": v["id"], "allowed": v["allow"] == json!(true) }),
                                    json!({ "type": "token", "sessionId": "main", "turnId": "t1", "text": "The build passes now." }),
                                    json!({ "type": "final", "sessionId": "main", "turnId": "t1", "text": "The build passes now. I added the missing import." }),
                                ] { let _ = push.send(ev); }
                                hist.lock().unwrap().push(json!({ "role": "assistant", "id": "b-1", "content": "The build passes now. I added the missing import.", "steps": [{ "what": "Listed 14 files in src", "ok": true }] }));
                                let _ = push.send(json!({ "type": "done", "sessionId": "main", "turnId": "t1" }));
                            }
                            "/api/chat/redo" => {
                                let mut h = hist.lock().unwrap();
                                let at = h.iter().rposition(|m| m["role"] == "user").unwrap();
                                h.truncate(at + 1);
                                let edited = v.get("text").is_some();
                                if edited { h[at]["content"] = v["text"].clone(); h[at]["versions"] = json!([{ "text": "Fix the build" }]); }
                                let text = h[at]["content"].clone();
                                drop(h);
                                reply(&mut s, 200, &json!({ "id": "u-1", "text": text, "edited": edited }));
                            }
                            "/api/guest" => reply(&mut s, 200, &if v["start"] == json!(true) { json!({ "id": "guest-ab12" }) } else { json!({ "ok": true }) }),
                            "/api/chat/compact" => {
                                let mut h = hist.lock().unwrap();
                                let cut = h.len().saturating_sub(2);
                                h.drain(..cut);
                                let kept = h.len();
                                drop(h);
                                reply(&mut s, 200, &json!({ "moved": cut, "kept": kept, "summed": true }));
                            }
                            "/api/chats/delete" => {
                                // One of them started working meanwhile: it stays.
                                let (stay, went): (Vec<Value>, Vec<Value>) = v["ids"].as_array().unwrap().iter().cloned().partition(|id| id == "old-2");
                                gone.lock().unwrap().extend(went.clone());
                                let failed: Vec<Value> = stay.iter().map(|id| json!({ "id": id, "error": "It is still working." })).collect();
                                reply(&mut s, 200, &json!({ "deleted": went, "failed": failed }));
                                let _ = push.send(json!({ "type": "chats-deleted", "ids": went }));
                            }
                            "/api/chat/msg-edit" => {
                                for m in hist.lock().unwrap().iter_mut() { if m["id"] == v["id"] { m["content"] = v["text"].clone(); m["edited"] = json!(1); } }
                                reply(&mut s, 200, &json!({ "ok": true }));
                            }
                            "/api/chat/msg-delete" => {
                                hist.lock().unwrap().retain(|m| m["id"] != v["id"]);
                                reply(&mut s, 200, &json!({ "ok": true }));
                            }
                            "/api/speak" => {
                                // A tenth of a second of silence, 16-bit mono at 22050 Hz.
                                let wav = lightsmith_page_chat::voice::wav::encode16(22050, &[0.0; 2205]);
                                let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: audio/wav\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", wav.len());
                                let _ = s.write_all(&wav);
                            }
                            "/api/chat/save-test" => reply(&mut s, 200, &json!({ "ok": true, "count": 3 })),
                            "/api/chat/save-lesson" => reply(&mut s, 200, &json!({ "ok": true, "count": 1, "name": "From my chats" })),
                            "/api/chat-hat" => reply(&mut s, 200, &json!({ "hat": v["hat"], "label": "Coding" })),
                            "/api/walk-key" => reply(&mut s, 200, &json!({ "ok": true, "name": "HF_TOKEN" })),
                            "/api/walk-run" => reply(&mut s, 200, &json!({ "ok": true, "result": "Finished with exit code 0 (success)." })),
                            "/api/turn-undo" => reply(&mut s, 200, &json!({ "text": "Put back 2 files." })),
                            _ => reply(&mut s, 200, &json!({ "ok": true })),
                        }
                    }
                    _ => reply(&mut s, 404, &json!({ "error": "not found" })),
                }
            });
        }
    });
    Fake { port, seen, push }
}

#[test]
fn the_page_lists_chats_streams_a_reply_answers_a_card_and_attaches_an_image() {
    let fake = start();
    let mut w = Window::new(fake.port);

    // The list comes in, and the most recent chat opens with its saved history.
    w.until("the chat list", |p| p.chats.len() == 2 && p.conv.session() == "chat-2");
    assert!(w.page.solo, "settings are read");
    w.page.open_chat("main", &mut w.cx);
    w.until("the history", |p| p.conv.chat.msgs.len() == 2);
    assert!(matches!(w.page.conv.items()[1], Item::Think(_)), "the saved reasoning is folded above the answer");
    w.until("the brain's status", |p| p.status == "Ready · Example 35B");

    // An image to attach, then a message with it on High.
    let dir = std::env::temp_dir().join(format!("lightsmith-chat-test-{}", fake.port));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("screen shot.png");
    std::fs::write(&png, [0x89u8, b'P', b'N', b'G', 1, 2, 3, 4]).unwrap();
    std::fs::write(dir.join("notes.txt"), "x").unwrap();
    w.page.attach_paths(vec![png, dir.join("notes.txt")], &mut w.cx);
    assert!(w.page.note.as_ref().unwrap().0.contains("notes.txt is not a PNG"));
    w.until("the upload", |p| p.attach.len() == 1);
    assert_eq!(fake.seen.lock().unwrap().upload_bytes, 8);
    assert_eq!(fake.seen.lock().unwrap().upload_name, "screen%20shot.png");

    w.page.effort = Effort::High;
    w.page.input = "Fix the build".into();
    w.page.send(&mut w.cx);
    assert!(w.page.attach.is_empty() && w.page.input.is_empty());
    w.until("the card", |p| p.conv.cards.contains_key("card-1"));
    let sent = fake.seen.lock().unwrap().posts.iter().find(|(p, _)| p == "/api/chat").unwrap().1.clone();
    assert_eq!(sent, json!({ "sessionId": "main", "text": "Fix the build", "effort": "high", "refs": ["0a1b2c3d"] }));
    assert!(w.page.conv.busy());
    let th = &w.page.conv.thinks["t1"];
    assert_eq!(th.needs, 1);
    assert_eq!(th.rows.len(), 3, "draft, step and the wait for approval: {:?}", th.rows);

    // Allow the card: the reply finishes, the answer shows under the panel and the list refreshes.
    w.page.answer("card-1", "yes", &mut w.cx);
    // While it's live, the answer shows under the panel (checked in the model tests); once done, the saved chat
    // replaces it, with ids.
    w.until("the answer", |p| !p.conv.busy());
    assert_eq!(w.page.conv.cards["card-1"].answer.as_deref(), Some("Allowed"));
    let approve = fake.seen.lock().unwrap().posts.iter().find(|(p, _)| p == "/api/approve").unwrap().1.clone();
    assert_eq!(approve, json!({ "id": "card-1", "allow": true }));

    // The finished turn is loaded again from the saved chat, with its ids: the menu under it works.
    w.until("the saved turn", |p| p.conv.meta.values().any(|m| m.id == "b-1"));
    assert_eq!(w.page.conv.chat.msgs.last().unwrap().text, "The build passes now. I added the missing import.");
    assert!(matches!(w.page.conv.items().iter().rev().nth(1), Some(Item::Think(_))), "its steps fold above it: {:?}", w.page.conv.items());
    let last = w.page.conv.chat.msgs.len() - 1;
    assert_eq!(w.page.conv.latest_answer(), Some(last));
    assert!(w.page.conv.menu(last, false).contains(&MenuAct::TryAgain));
    let mine = w.page.conv.chat.msgs.iter().rposition(|m| m.kind == bob_talk::chat::Kind::You).unwrap();
    assert!(w.page.conv.menu(mine, false).contains(&MenuAct::UndoChanges), "turn-changes is read");

    // Edit your message: taken back, changed, loaded again, then sent again with redo "edit".
    w.page.editing = Some((mine, "Fix the build and run the tests".into()));
    let edit = w.page.editing.clone();
    w.page.redo(edit, Effort::Medium, &mut w.cx);
    w.until("the resend", |_| fake.seen.lock().unwrap().posts.iter().any(|(p, b)| p == "/api/chat" && b.get("redo").is_some()));
    let posts = fake.seen.lock().unwrap().posts.clone();
    assert!(posts.iter().any(|(p, b)| p == "/api/chat/redo" && b == &json!({ "sessionId": "main", "id": "u-1", "text": "Fix the build and run the tests" })));
    assert!(posts.iter().any(|(p, b)| p == "/api/chat" && b == &json!({ "sessionId": "main", "text": "Fix the build and run the tests", "redo": "edit", "effort": "medium" })));
    w.until("the card again", |p| p.conv.cards.contains_key("card-2"));
    w.page.answer("card-2", "yes", &mut w.cx);
    w.until("the second answer", |p| !p.conv.busy());
    w.until("the saved turn again", |p| p.conv.meta.values().any(|m| m.versions == vec!["Fix the build".to_string()]));

    // Change a reply's words, save it as a test, undo the turn's changes, then delete it.
    let last = w.page.conv.chat.msgs.len() - 1;
    w.page.edit_reply(last, "Edited reply".into(), &mut w.cx);
    w.until("the edited reply", |p| p.conv.chat.msgs.last().map(|m| m.text == "Edited reply").unwrap_or(false));
    assert!(w.page.conv.meta[&last].edited);
    w.page.save_test(last, &mut w.cx);
    w.until("the saved test", |p| p.note.as_ref().map(|n| n.0.contains("3 saved tests")).unwrap_or(false));
    let mine = w.page.conv.chat.msgs.iter().rposition(|m| m.kind == bob_talk::chat::Kind::You).unwrap();
    w.page.undo_changes(mine, &mut w.cx);
    w.until("the undo", |p| p.note.as_ref().map(|n| n.0 == "Put back 2 files.").unwrap_or(false));
    let n = w.page.conv.chat.msgs.len();
    w.page.delete(n - 1, &mut w.cx);
    w.until("the delete", |p| p.conv.chat.msgs.len() == n - 1);

    // Voice: a reply read aloud (its words go without markdown; the WAV reaches the player, which on a machine with
    // no sound tools says so), and a recording transcribed and sent.
    w.page.note = None;
    w.page.read_aloud("**Done.** The build passes.", &mut w.cx);
    w.until("the spoken reply", |p| p.reading() || p.note.is_some());
    let spoken = fake.seen.lock().unwrap().posts.iter().rev().find(|(p, _)| p == "/api/speak").unwrap().1.clone();
    assert!(spoken["text"].as_str().unwrap().starts_with("Done. "), "{}", spoken);
    if let Some((e, true)) = &w.page.note { assert!(e.contains("audio player") || e.contains("speaker"), "{}", e); }
    w.page.stop_reading();
    let rec = lightsmith_page_chat::voice::wav::encode16(16000, &[0.1; 1600]);
    w.page.send_recording(rec.clone(), &mut w.cx);
    w.until("the transcribed message", |_| fake.seen.lock().unwrap().posts.iter().any(|(p, b)| p == "/api/chat" && b["text"] == "What time is it"));
    assert_eq!(fake.seen.lock().unwrap().upload_bytes, rec.len());
    w.until("its card", |p| p.conv.cards.contains_key("card-3"));
    w.page.answer("card-3", "no", &mut w.cx);
    w.until("its end", |p| !p.conv.busy());

    // Stop and a new chat.
    w.page.stop(&mut w.cx);
    w.until("stop", |_| fake.seen.lock().unwrap().posts.iter().any(|(p, _)| p == "/api/stop"));
    w.page.new_chat(&mut w.cx);
    assert!(w.page.conv.session().starts_with("chat-") && w.page.conv.chat.msgs.is_empty());
    for _ in 0..3 { w.frame(); }

    // Gaming mode holds Effort on Low.
    fake.push.send(json!({ "type": "gaming-lock", "on": true })).unwrap();
    w.until("the gaming lock", |p| p.conv.gaming == Some(true));
    assert_eq!(w.page.effort_now(), Effort::Low);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A walk-through card with a page to open, a key, a value and a command that can't be undone.
fn walk_event() -> Value {
    json!({ "type": "approval", "sessionId": "main", "turnId": "t1", "id": "w1", "text": "Connect Hugging Face", "walk": { "title": "Connect Hugging Face", "steps": [
        { "n": 1, "title": "Make a key", "do": "Press New token, pick Read, then copy it here.", "url": "https://huggingface.co/settings/tokens", "ask": "Paste HF_TOKEN here", "secret": "HF_TOKEN", "final": false, "run": "", "cwd": "" },
        { "n": 2, "title": "Pick a name", "do": "Say what the project is called.", "url": "", "ask": "Project name", "secret": "", "final": false, "run": "", "cwd": "" },
        { "n": 3, "title": "Install", "do": "Install the tool.", "url": "", "ask": "", "secret": "", "final": true, "run": "npm install", "cwd": "" } ] } })
}

#[test]
fn a_specialist_is_picked_a_lesson_saved_and_a_walk_through_card_answered_without_its_key() {
    let fake = start();
    let mut w = Window::new(fake.port);
    w.until("the chat list", |p| p.chats.len() == 2);
    w.page.open_chat("main", &mut w.cx);
    w.until("the picker", |p| p.answers.choices.len() == 2 && p.conv.chat.msgs.len() == 2);
    assert_eq!(w.page.answers.label(), "Automatic");
    w.page.set_answers("tinker", &mut w.cx);
    w.until("the pick is saved", |p| p.note.as_ref().is_some_and(|n| n.0.starts_with("Coding answers in this chat")));

    w.page.conv.meta.insert(1, lightsmith_page_chat::model::MsgMeta { id: "b-1".into(), ..Default::default() });
    assert!(w.page.conv.menu(1, false).contains(&MenuAct::SaveLesson));
    w.page.save_lesson(1, &mut w.cx);
    w.until("the lesson", |p| p.note.as_ref().is_some_and(|n| n.0.contains("has 1 lesson.")));

    let _ = fake.push.send(json!({ "type": "start", "sessionId": "main", "turnId": "t1" }));
    let _ = fake.push.send(walk_event());
    w.until("the walk-through card", |p| p.conv.cards.contains_key("w1"));
    w.page.walk_done("w1", &mut w.cx);
    assert!(w.page.conv.cards["w1"].walk.msg.starts_with("Paste HF_TOKEN first"), "a key step waits for its key");
    w.page.conv.cards.get_mut("w1").unwrap().text = "hf_secret".into();
    w.page.walk_done("w1", &mut w.cx);
    w.until("the key is saved", |p| p.conv.cards["w1"].walk.at == 1);
    assert_eq!(w.page.conv.cards["w1"].text, "", "the key is gone from the page");
    w.page.conv.cards.get_mut("w1").unwrap().text = "Lamp".into();
    w.page.walk_done("w1", &mut w.cx);
    w.page.walk_run("w1", &mut w.cx);
    w.until("the command ran", |p| p.conv.cards["w1"].walk.ran.get(&3).is_some_and(|r| r.starts_with("Ran: Finished")));
    w.page.walk_done("w1", &mut w.cx);
    assert!(w.page.conv.cards["w1"].answer.is_none(), "a step that can't be undone asks once more");
    w.page.walk_done("w1", &mut w.cx);
    assert_eq!(w.page.conv.cards["w1"].answer.as_deref(), Some("Did all 3 steps"));
    w.until("the answer is sent", |_| fake.seen.lock().unwrap().posts.iter().any(|(p, _)| p == "/api/approve"));
    let posts = fake.seen.lock().unwrap().posts.clone();
    let of = |path: &str| posts.iter().find(|(p, _)| p == path).unwrap().1.clone();
    assert_eq!(of("/api/chat-hat"), json!({ "sessionId": "main", "hat": "tinker" }));
    assert_eq!(of("/api/chat/save-lesson"), json!({ "sessionId": "main", "id": "b-1" }));
    assert_eq!(of("/api/walk-key"), json!({ "id": "w1", "step": 1, "value": "hf_secret" }));
    assert_eq!(of("/api/walk-run"), json!({ "id": "w1", "step": 3 }));
    let note: Value = serde_json::from_str(of("/api/approve")["note"].as_str().unwrap()).unwrap();
    assert_eq!(note, json!({ "done": 3, "stopped": false, "why": "", "values": { "2": "Lamp" } }), "the key is not in the answer");
}

#[test]
fn a_brain_that_is_not_there_is_said_plainly() {
    // A port with nothing on it.
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut w = Window::new(port);
    w.page.input = "hello".into();
    w.page.send(&mut w.cx);
    w.until("the problem line", |p| p.note.as_ref().map(|n| n.1).unwrap_or(false));
    assert!(w.page.note.as_ref().unwrap().0.contains("Can't reach"), "{:?}", w.page.note);
    assert!(!w.page.connected);
}

/// The Incognito button starts a chat the brain names, whose menu keeps nothing, and opening another chat lets it go.
/// Sum up and carry on sends the chat, shows the shorter one and says what it did.
#[test]
fn incognito_chats_and_sum_up_and_carry_on() {
    let fake = start();
    let posts = |path: &str| -> Vec<Value> { fake.seen.lock().unwrap().posts.iter().filter(|(p, _)| p == path).map(|(_, b)| b.clone()).collect() };
    let mut w = Window::new(fake.port);
    w.until("the switch", |p| p.extras.incognito_on);
    w.until("the list", |p| p.chats.len() == 2);
    w.page.new_incognito(&mut w.cx);
    w.until("the incognito chat", |p| p.conv.session() == "guest-ab12");
    assert_eq!(w.page.note.as_ref().map(|n| n.0.as_str()), Some(lightsmith_page_chat::extras::INCOGNITO_LINE));
    assert_eq!(posts("/api/guest"), vec![json!({ "start": true })]);

    w.page.open_chat("main", &mut w.cx);
    w.until("the history", |p| p.conv.chat.msgs.len() == 2);
    w.until("the incognito chat let go", |_| posts("/api/guest").last() == Some(&json!({ "end": "guest-ab12" })));

    w.page.conv.on_event(&json!({ "type": "chat-fill", "sessionId": "main", "used": 26000, "ctx": 32768 }));
    w.frame();
    w.page.sum_up(&mut w.cx);
    w.page.sum_up(&mut w.cx);
    w.until("the sum-up", |p| p.note.as_ref().is_some_and(|n| n.0.starts_with("Summed up 1 older message.")));
    assert_eq!(posts("/api/chat/compact"), vec![json!({ "sessionId": "main" })], "one press, one sum-up");
    assert!(w.page.conv.fill.is_none() && w.page.extras.summing.is_none());
    w.page.new_chat(&mut w.cx);
    w.frame();
    assert_eq!(posts("/api/guest").len(), 2, "leaving an ordinary chat ends nothing");
}

/// Delete on a chat's row and Select, with real clicks.
#[test]
fn chats_are_deleted_from_the_list_one_or_several() {
    let fake = start_with(true);
    let deletes = || -> Vec<Value> { fake.seen.lock().unwrap().posts.iter().filter(|(p, _)| p == "/api/chats/delete").map(|(_, b)| b.clone()).collect() };
    let mut w = Window::new(fake.port);
    w.until("the list", |p| p.chats.len() == 5 && p.conv.session() == "chat-2");

    // The list comes out over the conversation, and nothing below but picking a chat puts it away.
    w.list_out();
    // Delete shows on the row under the pointer; it asks in the row, and Cancel keeps the chat.
    // (The open chat's row has its own Delete, so the search leaves only the one meant.)
    w.page.search = "old notes".into();
    assert!(w.find("Delete").is_none(), "not on a row without the pointer");
    let title = w.find("Old notes").unwrap().center();
    w.hover(title);
    w.click("Delete");
    assert_eq!(w.page.remove.asking.as_deref(), Some("old-0"));
    assert_eq!(w.page.conv.session(), "chat-2", "pressing Delete doesn't open the chat");
    w.click("Cancel");
    assert!(w.page.remove.asking.is_none() && deletes().is_empty());
    let title = w.find("Old notes").unwrap().center();
    w.hover(title);
    w.click("Delete");
    w.click("Delete");
    w.until("the chat gone", |p| p.chats.len() == 4 && p.note.is_some());
    assert_eq!(deletes(), vec![json!({ "ids": ["old-0"] })]);
    assert_eq!(w.page.conv.session(), "chat-2", "the open chat stays open");
    assert!(w.page.list_open, "asking and deleting leave the list out");
    w.page.search.clear();

    // Select: clicks pick, Select all leaves the pinned chat out, and the open chat makes way for the next one.
    w.click("Select");
    w.click("Trip ideas");
    assert_eq!(w.page.remove.picked.iter().collect::<Vec<_>>(), vec!["old-1"]);
    assert_eq!(w.page.conv.session(), "chat-2", "a click picks, it doesn't open");
    w.click("Trip ideas");
    assert!(w.page.remove.picked.is_empty());
    w.click("Select all");
    w.click("Delete 3 chats");
    assert!(!w.page.remove.picking);
    w.until("the chats gone", |p| p.chats.len() == 2 && p.conv.session() != "chat-2");
    assert_eq!(deletes()[1], json!({ "ids": ["chat-2", "old-1", "old-2"] }));
    assert_eq!(w.page.conv.session(), "main");
    w.until("what stayed is said", |p| p.note.as_ref().is_some_and(|n| n.1 && n.0.contains("1 chat not deleted. It is still working.")));
    assert!(w.page.list_open, "picking and deleting several leave the list out");
    assert!(w.words().matches("1 chat not deleted.").count() >= 2, "said in the list too, which covers the line above the composer");
    // Esc puts the list away, and Select with it.
    w.click("Select");
    w.press(vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
    assert!(!w.page.list_open && !w.page.remove.picking);

    // The last chats: an empty one takes their place.
    fake.push.send(json!({ "type": "chats-deleted", "ids": ["main", "old-2"] })).unwrap();
    w.until("a new chat", |p| p.conv.session().starts_with("chat-") && p.conv.chat.msgs.is_empty());
}

/// Pictures of deleting one chat and several.
#[test]
fn pictures_of_deleting_chats() {
    let Ok(dir) = std::env::var("LIGHTSMITH_SHOT_DIR") else { return };
    for light in [false, true] {
        for what in ["one", "several"] {
            let fake = start_with(true);
            let mut w = Window::new(fake.port);
            lightsmith_ui::install(&w.egui, if light { lightsmith_ui::tokens::Theme::light() } else { lightsmith_ui::tokens::Theme::dark() });
            w.until("the list", |p| p.chats.len() == 5 && p.conv.session() == "chat-2");
            if what == "one" { w.page.remove.asking = Some("old-1".into()); }
            else { w.page.remove.picking = true; w.page.remove.picked = ["old-0", "old-1"].map(String::from).into(); }
            w.picture(egui::vec2(1180.0 - 208.0, 780.0), &std::path::Path::new(&dir).join(format!("delete-{what}-{}.png", if light { "light" } else { "dark" })));
        }
    }
}

/// Pictures of an incognito chat and of the sum-up offer.
#[test]
fn pictures_of_incognito_and_sum_up() {
    let Ok(dir) = std::env::var("LIGHTSMITH_SHOT_DIR") else { return };
    // A window a picture: the renderer gets its fonts with a window's first frames only.
    for (light, incognito) in [(false, false), (true, false), (false, true), (true, true)] {
        let fake = start();
        let mut w = Window::new(fake.port);
        lightsmith_ui::install(&w.egui, if light { lightsmith_ui::tokens::Theme::light() } else { lightsmith_ui::tokens::Theme::dark() });
        w.until("the list", |p| p.chats.len() == 2 && p.extras.incognito_on);
        if incognito {
            w.page.new_incognito(&mut w.cx);
            w.until("the incognito chat", |p| p.conv.session() == "guest-ab12");
        } else {
            w.page.open_chat("main", &mut w.cx);
            w.until("the history", |p| p.conv.chat.msgs.len() == 2);
            w.page.conv.on_event(&json!({ "type": "chat-fill", "sessionId": "main", "used": 26000, "ctx": 32768 }));
        }
        let name = format!("{}-{}.png", if incognito { "incognito" } else { "sum-up" }, if light { "light" } else { "dark" });
        w.picture(egui::vec2(1180.0 - 208.0, 780.0), &std::path::Path::new(&dir).join(name));
    }
}

#[test]
fn the_chat_list_comes_out_under_the_pointer_and_goes_back() {
    let fake = start();
    let mut w = Window::new(fake.port);
    w.until("the chats", |p| p.chats.len() == 2 && p.conv.session() == "chat-2");
    let (edge, inside, away) = (egui::pos2(10.0, 300.0), egui::pos2(200.0, 600.0), egui::pos2(800.0, 300.0));
    assert!(!w.page.list_open && !w.words().contains("Search chats"), "only the edge shows");
    // Crossing the edge does nothing; resting on it brings the list out.
    w.hover(away);
    w.hover(edge);
    w.hover(away);
    w.rest();
    assert!(!w.page.list_open);
    w.list_out();
    assert!(w.words().contains("Search chats"));
    // It stays under the pointer, and goes back once the pointer leaves.
    w.hover(inside);
    w.rest();
    assert!(w.page.list_open);
    w.hover(away);
    assert!(w.page.list_open, "a slip off the edge isn't enough");
    w.rest();
    assert!(!w.page.list_open && !w.words().contains("Search chats"));
    // A search or a selection under way keeps it out; a click outside puts it away.
    w.list_out();
    w.page.search = "every".into();
    w.hover(away);
    w.rest();
    assert!(w.page.list_open);
    w.click_at(away);
    assert!(!w.page.list_open && w.page.search.is_empty());
    w.list_out();
    w.click("Select");
    w.hover(away);
    w.rest();
    assert!(w.page.list_open && w.page.remove.picking);
    w.press(vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
    assert!(!w.page.list_open && !w.page.remove.picking);
    // Picking a chat opens it and puts the list away, even with the pointer still on the edge.
    w.list_out();
    w.click("Everyday questions");
    assert_eq!(w.page.conv.session(), "main");
    assert!(!w.page.list_open);
    // A click on the edge works too, and coming back to the page finds it tucked away.
    w.hover(away);
    w.rest();
    w.click_at(edge);
    assert!(w.page.list_open);
    use lightsmith_shell::Page;
    w.page.on_front(&mut w.cx);
    w.rest();
    assert!(!w.page.list_open, "the pointer was on the edge already");
}

#[test]
fn pictures_of_the_page() {
    let Ok(dir) = std::env::var("LIGHTSMITH_SHOT_DIR") else { return };
    for light in [false, true] {
        let fake = start();
        let mut w = Window::new(fake.port);
        lightsmith_ui::install(&w.egui, if light { lightsmith_ui::tokens::Theme::light() } else { lightsmith_ui::tokens::Theme::dark() });
        w.until("the list", |p| p.chats.len() == 2);
        w.page.open_chat("main", &mut w.cx);
        w.until("the history", |p| p.conv.chat.msgs.len() == 2);
        w.page.input = "Fix the build".into();
        w.page.send(&mut w.cx);
        w.until("the card", |p| p.conv.cards.contains_key("card-1"));
        if let Some(th) = w.page.conv.thinks.get_mut("t1") { th.open = true; }
        w.page.input = "Also check the tests".into();
        // The chat memory meter beside Size, as a reply's chat-fill leaves it.
        w.page.conv.on_event(&serde_json::json!({ "type": "chat-fill", "sessionId": "main", "used": 21000, "ctx": 32768 }));
        // The speed readout beside it, as a reply's reply-speed leaves it.
        w.page.conv.on_event(&serde_json::json!({ "type": "reply-speed", "sessionId": "main", "speed": { "total": { "requests": 1, "reported": 1, "writeTps": 52.3, "readTps": 2140.0, "wallMs": 6100.0 }, "requests": [] } }));
        // Jobs: a receipt under the earlier answer, the time bar and Stop after this step.
        w.page.conv.receipts.insert(1, lightsmith_page_chat::model::parse_receipt(&serde_json::json!([
            { "kind": "page", "what": "Read", "url": "https://docs.example/build" },
            { "kind": "file", "what": "Edited", "path": "C:\\work\\app\\build.rs", "undo": "abc123def456" },
            { "kind": "command", "what": "Ran", "text": "cargo build" } ])));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
        w.page.conv.clock = Some((now - 240_000, now + 360_000));
        w.page.soft_stop = true;
        // What was decided alone.
        w.page.conv.decisions.insert(1, lightsmith_page_chat::model::parse_decisions(&json!([{ "pick": "Kept the build in release mode", "others": "debug", "why": "it is what the project uses", "change": "one flag" }])));
        w.picture(egui::vec2(1180.0 - 208.0, 780.0), &std::path::Path::new(&dir).join(if light { "chat-light.png" } else { "chat-dark.png" }));
        // The chat list out over it.
        let mut w = Window::new(fake.port);
        lightsmith_ui::install(&w.egui, if light { lightsmith_ui::tokens::Theme::light() } else { lightsmith_ui::tokens::Theme::dark() });
        w.until("the list", |p| p.chats.len() == 2);
        w.page.list_open = true;
        w.picture(egui::vec2(1180.0 - 208.0, 780.0), &std::path::Path::new(&dir).join(if light { "chat-list-light.png" } else { "chat-list-dark.png" }));
        // The rented GPU switch and the Hire it card (a new window: a picture uses up the window's textures).
        let fake = start();
        let mut w = Window::new(fake.port);
        lightsmith_ui::install(&w.egui, if light { lightsmith_ui::tokens::Theme::light() } else { lightsmith_ui::tokens::Theme::dark() });
        w.until("the list", |p| p.chats.len() == 2);
        w.page.open_chat("main", &mut w.cx);
        w.until("the history", |p| p.conv.chat.msgs.len() == 2);
        w.page.conv.on_event(&serde_json::json!({ "type": "rent", "action": "slot", "rental": "Qwen 35B" }));
        w.page.conv.rent_on = true;
        w.page.conv.on_event(&serde_json::json!({ "type": "offer-rent", "id": "r1", "sessionId": "main", "rental": { "name": "Qwen 35B", "service": "Lambda (a machine by the minute)", "plain": true, "noTimer": true, "cardsText": "48 GB card" }, "est": "about $0.31", "price": "about $1.20 an hour plus the minutes it takes to start", "why": "a very long file", "startMinutes": 5, "blocked": "", "carryOn": true }));
        w.picture(egui::vec2(1180.0 - 208.0, 780.0), &std::path::Path::new(&dir).join(if light { "chat-rent-light.png" } else { "chat-rent-dark.png" }));
        // The walk-through card, in a window of its own (a picture draws its fonts and icons once per window).
        let mut w = Window::new(fake.port);
        lightsmith_ui::install(&w.egui, if light { lightsmith_ui::tokens::Theme::light() } else { lightsmith_ui::tokens::Theme::dark() });
        w.until("the list", |p| p.chats.len() == 2);
        w.page.open_chat("main", &mut w.cx);
        w.until("the history", |p| p.conv.chat.msgs.len() >= 2 && !p.answers.choices.is_empty());
        w.page.conv = lightsmith_page_chat::model::Conversation::new("main", true);
        w.page.conv.on_event(&json!({ "type": "start", "sessionId": "main", "turnId": "t1" }));
        w.page.conv.on_event(&walk_event());
        w.picture(egui::vec2(1180.0 - 208.0, 780.0), &std::path::Path::new(&dir).join(if light { "walk-light.png" } else { "walk-dark.png" }));
    }
}

#[test]
fn a_company_head_has_its_own_chat_above_the_list() {
    let fake = start();
    let mut w = Window::new(fake.port);
    w.until("the heads", |p| p.heads.len() == 2);
    assert_eq!(w.page.working, ["head-claude", "chat-2"]);
    assert_eq!(w.page.heads[0].tip, "Anthropic's model. About $1.50 of $20 spent this month.");
    assert_eq!(w.page.heads[1].detail, "Add its key in Settings, Chat heads");
    w.page.open_chat("head-claude", &mut w.cx);
    assert_eq!(w.page.head().unwrap().name, "Claude");
    // The Rented GPU switch never applies there.
    w.page.conv.rented = "Big one".into();
    w.page.conv.rent_on = true;
    assert!(!w.page.renting());
    w.page.input = "Hello".into();
    w.page.send(&mut w.cx);
    w.until("the message", |_| fake.seen.lock().unwrap().posts.iter().any(|(p, _)| p == "/api/chat"));
    let sent = fake.seen.lock().unwrap().posts.iter().find(|(p, _)| p == "/api/chat").unwrap().1.clone();
    assert_eq!(sent, json!({ "sessionId": "head-claude", "text": "Hello", "effort": "low" }));
    if let Ok(dir) = std::env::var("LIGHTSMITH_SHOT_DIR") { w.picture(egui::vec2(1100.0, 640.0), &std::path::Path::new(&dir).join("chat-heads.png")); }
}
