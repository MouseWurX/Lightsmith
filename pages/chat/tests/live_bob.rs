// The chat page against a running Bob brain (the Node program), for a check by hand:
//
//   LIGHTSMITH_LIVE_PORT=7791 [LIGHTSMITH_SHOT_DIR=dir] cargo test --release -p lightsmith-page-chat --test live_bob -- --nocapture
//
// It starts a new chat, so it never changes an existing one. The model must answer "please ask me" with the ask_user
// tool and "look around" with a tool call (a scripted model server does). Skipped when LIGHTSMITH_LIVE_PORT isn't set.
mod common;
use common::Window;
use lightsmith_page_chat::model::{CardKind, Effort, Item, MenuAct, RowKind};

fn send(w: &mut Window, text: &str) {
    w.page.input = text.into();
    w.page.send(&mut w.cx);
    w.until("the reply to start", |p| p.conv.busy());
}

fn last_answer(w: &Window) -> String {
    let items = w.page.conv.items();
    match items.iter().rev().find(|i| matches!(i, Item::Answer(_))) {
        Some(Item::Answer(t)) => w.page.conv.thinks[t].answer().unwrap_or("").to_string(),
        // Once done, the saved chat replaces the live turn: the answer is the last reply.
        _ => w.page.conv.chat.msgs.iter().rev().find(|m| m.kind == bob_talk::chat::Kind::Bob).map(|m| m.text.clone()).unwrap_or_default(),
    }
}

#[test]
fn the_chat_page_against_a_running_brain() {
    let Some(port) = std::env::var("LIGHTSMITH_LIVE_PORT").ok().and_then(|p| p.parse().ok()) else { return };
    let mut w = Window::new(port);
    w.until("the chat list", |p| p.connected && !p.status.is_empty());
    w.page.new_chat(&mut w.cx);
    let sid = w.page.conv.session().to_string();

    // A streamed reply, in the reasoning panel while it's written, then whole under it.
    send(&mut w, "hello");
    w.until("the answer", |p| !p.conv.busy());
    w.until("the saved answer", |p| p.conv.latest_answer().is_some());
    let a = last_answer(&w);
    println!("answer: {:?}", a);
    assert!(a.contains("short answer"), "{:?} {:?}", a, w.page.conv.chat.msgs);

    // Try again, then Edit: the brain keeps the earlier answers as versions of your message.
    w.until("the saved turn", |p| p.conv.latest_answer().map(|i| p.conv.meta.contains_key(&i)).unwrap_or(false));
    let i = w.page.conv.latest_answer().unwrap();
    assert!(w.page.conv.menu(i, false).contains(&MenuAct::TryAgain), "{:?}", w.page.conv.menu(i, false));
    w.page.redo(None, Effort::Low, &mut w.cx);
    w.until("the new answer", |p| p.conv.busy());
    w.until("the new answer to finish", |p| !p.conv.busy());
    w.until("the version", |p| p.conv.meta.values().any(|m| m.versions.len() == 1));
    let mine = w.page.conv.chat.msgs.iter().rposition(|m| m.kind == bob_talk::chat::Kind::You).unwrap();
    w.page.redo(Some((mine, "hello, edited".into())), Effort::Low, &mut w.cx);
    w.until("the edited send", |p| p.conv.busy());
    w.until("the edited answer", |p| !p.conv.busy());
    w.until("two versions", |p| p.conv.meta.values().any(|m| m.versions.len() == 2));
    assert!(w.page.conv.chat.msgs.iter().any(|m| m.text == "hello, edited"));
    let last = w.page.conv.latest_answer().unwrap();
    w.page.edit_reply(last, "A corrected reply.".into(), &mut w.cx);
    w.until("the corrected reply", |p| p.conv.chat.msgs.iter().any(|m| m.text == "A corrected reply."));
    let last = w.page.conv.latest_answer().unwrap();
    assert!(w.page.conv.meta[&last].edited);
    w.page.save_test(last, &mut w.cx);
    w.until("the saved test", |p| p.note.as_ref().map(|n| n.0.starts_with("Saved as a test")).unwrap_or(false));
    if let Ok(dir) = std::env::var("LIGHTSMITH_SHOT_DIR") {
        w.page.editing = Some((mine, "hello, edited".into()));
        w.picture(egui::vec2(972.0, 780.0), &std::path::Path::new(&dir).join("chat-edit.png"));
        w.page.editing = None;
    }
    let n = w.page.conv.chat.msgs.len();
    w.page.delete(last, &mut w.cx);
    w.until("the delete", |p| p.conv.chat.msgs.len() < n);
    println!("menu, Try again, Edit, Delete and Save as a test: ok");

    // Read aloud: the brain answers with a WAV, or says why it can't (no voice set up).
    w.page.note = None;
    w.page.read_aloud("Here is a **short** answer.", &mut w.cx);
    w.until("the voice", |p| p.reading() || p.note.is_some());
    println!("read aloud: {:?}", w.page.note);
    w.page.stop_reading();

    // A question card, answered with a choice.
    send(&mut w, "please ask me");
    w.until("the question card", |p| p.conv.cards.values().any(|c| c.kind == CardKind::Ask && c.answer.is_none()));
    let id = w.page.conv.cards.values().find(|c| c.kind == CardKind::Ask).unwrap().id().to_string();
    println!("card: {}", w.page.conv.cards[&id].ev);
    w.page.answer(&id, "pick:Blue", &mut w.cx);
    w.until("the reply after the card", |p| !p.conv.busy());
    w.until("the saved reply", |p| p.conv.latest_answer().map(|i| p.conv.meta.contains_key(&i)).unwrap_or(false));
    println!("after the card: {:?}", last_answer(&w));
    assert!(last_answer(&w).starts_with("Done."));

    // A tool step in the panel.
    send(&mut w, "look around");
    w.until("the tool reply", |p| !p.conv.busy());
    let steps = w.page.conv.thinks.values().flat_map(|t| t.rows.iter()).filter(|r| r.kind == RowKind::Step).count();
    let traced = w.page.conv.thinks.values().any(|t| !t.trace.is_empty());
    println!("steps: {}, record: {}", steps, traced);
    assert!(steps > 0 || traced);

    // An image: stored by the brain, then sent with a message.
    let png = std::env::var("LIGHTSMITH_LIVE_PNG").unwrap_or_default();
    if !png.is_empty() {
        w.page.attach_paths(vec![png.into()], &mut w.cx);
        w.until("the upload", |p| p.attach.len() == 1 || p.note.as_ref().map(|n| n.1).unwrap_or(false));
        assert_eq!(w.page.attach.len(), 1, "{:?}", w.page.note);
        println!("attached: {:?}", w.page.attach[0]);
        send(&mut w, "hello with a picture");
        w.until("the reply with the picture", |p| !p.conv.busy());
    }

    // Stop.
    send(&mut w, "hello");
    w.page.stop(&mut w.cx);
    w.until("the stop", |p| !p.conv.busy());

    // The new chat is in the list, and opens again from its saved history.
    w.until("the list to show the new chat", |p| p.chats.iter().any(|c| c.id == sid));
    let other = w.page.chats.iter().find(|c| c.id != sid).map(|c| c.id.clone());
    if let Some(o) = other { w.page.open_chat(&o, &mut w.cx); w.until("the other chat", |p| p.conv.session() == o); }
    w.page.open_chat(&sid, &mut w.cx);
    w.until("the saved history", |p| p.conv.chat.msgs.iter().filter(|m| m.kind == bob_talk::chat::Kind::You).count() >= 4);
    println!("history: {} messages, items {:?}", w.page.conv.chat.msgs.len(), w.page.conv.items());

    if let Ok(dir) = std::env::var("LIGHTSMITH_SHOT_DIR") {
        w.picture(egui::vec2(972.0, 780.0), &std::path::Path::new(&dir).join("chat-live.png"));
    }
}
