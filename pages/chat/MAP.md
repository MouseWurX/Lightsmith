# Chat page: code map

`lightsmith-page-chat`. The module notes at the top of each file say more.

| File | What it holds |
|---|---|
| `src/lib.rs` | `ChatPage` (the `Page` impl): chat list, open, new, send, stop, approve, redo, edit, delete, undo, attachments, settings. `show` also takes `Ctx::open_chat` from other pages. |
| `src/model.rs` | No drawing: the chat list, the conversation built from the event stream, cards, Effort, request bodies. Tested on a fake event stream. |
| `src/view.rs` | Drawing: chat list, header, messages, reasoning panels, cards, composer. |
| `src/voice.rs` | Read aloud and push-to-talk dictation. |
| `tests/fake_brain.rs`, `tests/live_bob.rs`, `tests/common/` | The page against a fake brain, and against Bob's real brain when one is running. |
