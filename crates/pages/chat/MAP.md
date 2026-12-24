# crates/pages/chat: code map

The chat page, one crate (`lightsmith-page-chat`): the chat list, the conversation with its reasoning panels and
approval cards, the composer, voice, and the chat memory meter with Size. It talks to the brain's local API only.

| What | Where | Brain routes and events |
|---|---|---|
| The page: state, settings it reads, `open_chat`, `new_chat`, sending, stopping, cards, redo, edit, delete, Undo changes, save as a test, attachments; `finds` lists chats for Find anything | src/lib.rs `ChatPage` | GET /api/settings, /api/chats, /api/history, /api/turn-changes; POST /api/chat, /api/chat/redo, /api/approve, /api/stop, /api/refs, /api/turn-undo |
| Size: the main chat's memory (`sessionCtx.normal`, None is Automatic), saved with the other sessions' sizes kept | src/lib.rs `ChatPage::set_size`; src/model.rs `SIZES`, `size_from`, `size_body`, `size_label`, `size_tip` | POST /api/settings { sessionCtx } |
| The chat memory meter: how full the memory was on the last reply | src/model.rs `Fill`, `Conversation::fill`, `MEMORY_TIP`, `tokens_text` | the `chat-fill` event; `fill` on a saved answer in /api/history |
| Who answers in this chat: Automatic or a specialist | src/model.rs `Answers`; src/lib.rs `set_answers`; src/view.rs `answers_picker` | GET, POST /api/chat-hat |
| The walk-through card: steps only you can do; a key goes to the locked store and leaves the page | src/model.rs `Walk`, `CardState::walk_*`; src/lib.rs `walk_done`, `walk_run`; src/view.rs `walk_card` | `approval` with `walk`; POST /api/walk-key, /api/walk-run, /api/approve |
| Save as a lesson, in a reply's menu | src/lib.rs `save_lesson` | POST /api/chat/save-lesson |
| Decided without asking: the choices the assistant made alone, folded under the answer | src/model.rs `Decision`; src/view.rs `decided` | `decisions` on a saved answer in /api/history |
| The speed readout: the last reply's generation speed in the header, every number on hover (prompt processing, cache, time to first token, speculative tokens accepted, per request); "not reported" where the engine or service gave nothing | src/model.rs `Speed`, `Speed::label`, `Speed::detail`; src/view.rs `speed_readout` | the `reply-speed` event; `speed` on a saved answer in /api/history (crates/brain/src/agent/speed.rs) |
| Conversation model, no drawing: messages, reasoning panels, cards, menu, history loading, events | src/model.rs `Conversation` | /api/events |
| Incognito chats (the brain's guest chats: start, let go when another chat opens, a menu that keeps nothing) and "Sum up and carry on" above the composer from 70% of the memory | src/extras.rs `Extras`, `ChatPage::new_incognito`, `leave`, `sum_up`, `extras_reply`, `sum_up_row`, `allowed` | GET /api/harness; POST /api/guest, /api/chat/compact |
| Deleting chats: Delete on the open chat's row and the one under the pointer (asked once, in the row); Select picks several, Select all takes what the search shows except pinned chats; the next latest chat opens when the open one goes | src/remove.rs `Remove`, `Act`, `ChatPage::remove_act`, `chats_gone`, `search_row`, `on_row`, `ask`; src/view.rs `chat_list` | POST /api/chats/delete { ids }; the `chats-deleted` event |
| Company chat heads above the chat list (name, model or what it needs, cost on hover) and the Working mark on any chat with a job; no Size or Rented GPU in a head's chat | src/model.rs `HeadInfo`, `parse_heads`; src/lib.rs `ChatPage::head`; src/view.rs `chat_list` | GET /api/chat-heads; the `chat-heads` and `head-talk` events |
| A due reminder as a note in the chat | src/model.rs `Conversation::on_event` | the `reminder` event |
| Offer cards (Hire it, Set it up, Use it, Switch it on, Add the folder), kept after their turn until answered; the "Rented GPU" switch above Attach (your messages go with `rent: true`); lines for what a rented machine does and costs | src/model.rs `Offer`, `offer_of`, `offer_done`, `rent_line`, `CardState::stays`, `Conversation::rented`; src/lib.rs `answer`, `toggle_rent`, `renting`; src/view.rs `offer_card` | the `offer-rent`, `offer-setup` and `rent` events; POST /api/rent/answer, /api/setup/answer, /api/rent/forget; `rented` in GET /api/status |
| The model's own reasoning, live in the reasoning panel (one growing row per stretch, newest 20,000 characters, never a step or the answer; head says Thinking) | src/model.rs `Think::thought`, `Think::thinking`, `RowKind::Thought`, `THOUGHT_KEEP`; src/view.rs `think_panel` | the `think-start` and `think` events |
| Settings read again when the page comes back to the front or the brain says `settings-changed` (Show reasoning and the rest apply without a restart) | src/lib.rs `ChatPage::on_front`, `on_event` | GET /api/settings |
| Drawing: chat list, header (title, memory meter, Size, status badge), messages, cards, composer (Attach, Effort, Read aloud, Dictate, Send, Stop) | src/view.rs `show`, `header`, `memory_meter`, `size_picker`, `composer`, `effort_picker` | |
| Jobs helpers (Settings, Jobs): the job receipt under an answer (Open, Undo), the time bar above the composer, Stop after this step beside Stop (softStop on), file:line links in replies (fileLinks on, opening the editor set in jobHelps.editor) | src/model.rs `ReceiptItem`, `parse_receipt`, `receipt_summary`, `clock_text`, `file_lines`, `link_file_lines`, `editor_url`, `Conversation::receipts`, `clock`; src/view.rs `receipt`, `composer`; src/lib.rs `stop_after`, `undo_receipt` | the `job-clock` event; `receipt` on a saved answer in /api/history; POST /api/stop-after, /api/jobs/undo |
| Password box: passwords the assistant made, with Copy and Dismiss; kept only while the chat is open, never saved | src/model.rs `Secret`, `Conversation::secrets`; src/view.rs `secret` | the `secret-note` event |
| Voice: playing replies, push-to-talk | src/voice.rs `Player`, `Recorder` | POST /api/speak, /api/transcribe |
| Mesh notes: a reply another of your devices writes (Borrow a brain) or hands back, a pairing ask, a device paired | src/model.rs `on_event` ("borrow", "pair-ask", "pair-done") | the `borrow` event (crates/brain/src/agent/live.rs `borrowed`), `pair-ask` and `pair-done` (crates/brain/src/mesh_pair) |
| Tests: the page against a fake brain, drawn headless; pictures with `LIGHTSMITH_SHOT_DIR=dir` | tests/fake_brain.rs (`pictures_of_the_page`), tests/common/ | |
| A check by hand against a running Bob brain | tests/live_bob.rs | |

The brain side of the chat memory (trimming old chat to fit Size): `crates/brain/src/agent/MAP.md` and
`docs/handoffs/chat-memory.md`.
