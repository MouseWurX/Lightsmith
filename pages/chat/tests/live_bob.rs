// The chat page against a running Bob brain (the Node program), for a check by hand:
//
//   LIGHTSMITH_LIVE_PORT=7791 [LIGHTSMITH_SHOT_DIR=dir] cargo test --release -p lightsmith-page-chat --test live_bob -- --nocapture
//
// It starts a new chat, so it never changes an existing one. The model must answer "please ask me" with the ask_user
// tool and "look around" with a tool call (a scripted model server does). Skipped when LIGHTSMITH_LIVE_PORT isn't set.
mod common;
use common::Window;
use lightsmith_page_chat::model::{CardKind, Item, RowKind};

fn send(w: &mut Window, text: &str) {
    w.page.input = text.into();
    w.page.send(&mut w.cx);
    w.until("the reply to start", |p| p.conv.busy());
}

fn last_answer(w: &Window) -> String {
    let items = w.page.conv.items();
    match items.iter().rev().find(|i| matches!(i, Item::Answer(_))) {
        Some(Item::Answer(t)) => w.page.conv.thinks[t].answer().unwrap_or("").to_string(),
        _ => String::new(),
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
    let a = last_answer(&w);
    println!("answer: {:?}", a);
    assert!(a.contains("short answer"), "{:?} {:?}", a, w.page.conv.chat.msgs);

    // A question card, answered with a choice.
    send(&mut w, "please ask me");
    w.until("the question card", |p| p.conv.cards.values().any(|c| c.kind == CardKind::Ask && c.answer.is_none()));
    let id = w.page.conv.cards.values().find(|c| c.kind == CardKind::Ask).unwrap().id().to_string();
    println!("card: {}", w.page.conv.cards[&id].ev);
    w.page.answer(&id, "pick:Blue", &mut w.cx);
    w.until("the reply after the card", |p| !p.conv.busy());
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
