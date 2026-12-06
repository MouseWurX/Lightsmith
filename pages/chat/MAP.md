# pages/chat: code map

The Chat page on the brain's local API.

| Where | What |
|---|---|
| `src/lib.rs` `ChatPage` | The page: brain calls, `open_chat`, `new_chat`, edit, redo, delete, undo, save as a test; `finds` lists chats for Find anything |
| `src/model.rs` | State with no drawing: chat list, Effort, attachments, reasoning panel (`Think`), approval cards (`CardState`), message menu, history |
| `src/view.rs` | Draws the page: chat list, conversation, cards, composer |
| `src/voice.rs` | Read aloud playback and dictation recording |
| `tests/fake_brain.rs` | The page against a fake HTTP brain |
| `tests/live_bob.rs` | Against a running brain, by hand |
