// The window-wide voice switches on the chat page: Read aloud is kept in the shared preferences (so Settings and
// every chat see the same switch), and the wake word turns a transcribed "Hey Lightsmith, ..." into a message.
use lightsmith_page_chat::ChatPage;
use lightsmith_shell::{Brain, Ctx, Page};
use serde_json::json;

fn page() -> (ChatPage, Ctx) {
    // Port 9 (discard): nothing answers, and nothing here waits for an answer.
    let (cx, _rx) = Ctx::new(Brain::new(9), || {});
    (ChatPage::new(), cx)
}

#[test]
fn read_aloud_is_one_switch_shared_with_settings() {
    let (mut p, mut cx) = page();
    let egui = egui::Context::default();
    p.set_read_replies(true, &mut cx);
    assert!(cx.prefs.on("bob-speak", false), "the button saves the switch");
    cx.prefs.set("bob-speak", json!(false)).unwrap(); // turned off in Settings
    p.tick(&egui, &mut cx);
    assert!(!p.read_replies, "the page follows Settings");
}

#[test]
fn the_wake_word_sends_what_follows_it() {
    let (mut p, mut cx) = page();
    p.wake_heard("Some talk in the room.", &mut cx);
    assert!(p.conv.chat.msgs.is_empty(), "speech without the wake word is ignored");
    p.wake_heard("Hey Lightsmith, what time is it?", &mut cx);
    assert_eq!(p.conv.chat.msgs.last().map(|m| m.text.as_str()), Some("what time is it?"));
    p.wake_heard("Hey Lightsmith.", &mut cx);
    assert!(p.armed_until.is_some(), "the wake word alone waits for the request");
    p.wake_heard("Remind me at five", &mut cx);
    assert_eq!(p.conv.chat.msgs.last().map(|m| m.text.as_str()), Some("Remind me at five"));
    assert!(p.armed_until.is_none());
}

#[test]
fn the_wake_word_stays_off_until_turned_on() {
    let (mut p, mut cx) = page();
    let egui = egui::Context::default();
    p.tick(&egui, &mut cx);
    assert!(!p.wake_on && !p.listening, "no microphone until Settings, Voice, Wake word is on");
}
