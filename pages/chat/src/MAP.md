# Chat page (pages/chat/src)

| File | What it does | Main items |
|---|---|---|
| lib.rs | The page: chat list, replies, voice and the window-wide read aloud and wake word switches | `ChatPage` (`set_read_replies`, `listen`, `wake_heard`, `tick`) |
| model.rs | Chat state built from the brain's history and events | |
| view.rs | Drawing: conversation, composer, ReadToggle, the "Listening for" badge | |
| voice.rs | Microphone recording and spoken replies | `Recorder` (`take_samples`) |
| wake.rs | Wake word: voice activity with Bob's thresholds, "Hey Lightsmith" match | `Listener`, `wake_word`, `heard`, `ARMED_FOR` |

Tests: `pages/chat/tests/switches.rs` (read aloud and wake word), `tests/common/mod.rs` (frame calls `tick`).
