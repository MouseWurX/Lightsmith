# Handoff: the model's reasoning in the chat, and switches that work on the first try

Parity with Bob's Dec 6-7 2026 changes (feature parity, not Bob's look or wording):

- Bob `bc9a73b` and `428d53f`: the model's thinking shows inside the answer's bubble in the chat (not only in a
  separate thinking window), as a quiet line that grows while the model thinks, with no height caps or inner scroll
  boxes. It is not a step.
- Bob `263bf54`, `25032b4`, `4b35661`, `5608540` and the owner's report: options did not take on the first try.

## What changed

1. **Brain** (`crates/brain/src/agent/stream.rs`, `remote.rs`, `live.rs`). The reply stream now reads the model's reasoning
   (`delta.reasoning_content`, or `delta.reasoning` from some services) into `Streamed::reasoning` and hands each piece
   on (`chat_seen`). `Live::reply` sends `think-start` (with `who`: main or reviewer, and the model) once per reply,
   then `think` events. Reasoning is never added to the answer. `chat` keeps its old signature for every other caller.
2. **Chat page** (`crates/pages/chat/src/model.rs`, `view.rs`). `think` events go into the turn's reasoning panel as a
   `RowKind::Thought` row that grows; a `think-start` begins a new row (the review model gets its own). The newest
   20,000 characters are kept (`THOUGHT_KEEP`, as Bob). The head reads "Thinking" while reasoning streams. Reasoning
   is not a step, not the answer, and never lands in the chat. With Show reasoning off, it is not shown. The panel has
   no height cap and takes the chat's width.
3. **Settings page** (`crates/pages/settings/src/lib.rs`). The first-try bug: a read sent before a save landed (the page's
   first reads still answering, or another switch's read-back) carried the old value. It flipped the switch back and
   said "Not saved: the brain kept the previous value". Now a setting whose save is under way is held (`Hold`): reads
   are numbered (`get:<n>:<route>`), and only a read sent after the save was answered shows what the brain kept. A
   switch waiting on its privacy card stays as set until the card is answered; Cancel reads the real value back.
4. **Chat picks up Settings changes** (`shell` `Page::on_front`, `app` `App::shown`, chat `on_front`). The chat page
   read /api/settings only at start, so Show reasoning, Plain status messages, and Try again, Edit and Delete applied
   only after a restart. It now reads them again when it comes back to the front, and on a `settings-changed` event.

## Tested

- `cargo build --release --locked --workspace && cargo test --release --locked --workspace` (see the PR).
- New tests: `the_models_reasoning_grows_in_the_panel_and_is_never_the_answer_or_a_step`,
  `a_long_think_keeps_its_newest_part_and_reasoning_off_shows_none` (chat model);
  `a_switch_works_on_the_first_try_while_older_reads_are_still_answering`,
  `a_switch_waiting_on_its_privacy_card_stays_on_until_answered` (settings); the remote stream test checks reasoning
  is handed on apart from the answer.

## Not yet checked in the app

- A reasoning model (Qwen 4 with planning effort, or a cloud brain) on Lamplight, with Show reasoning on: the panel's
  Reasoning row should grow while it thinks, then the answer appears below.
- Settings: flip two switches quickly right after opening Settings; both should stay as set and say Saved.
- Turn Show reasoning off in Settings, go back to Chat: the next reply streams in the chat with no panel.
- With Bob's Node brain behind Lightsmith, reasoning reaches the chat only from a Bob build that sends think events to
  the chat (Bob's Dec 6 change); the Rust brain sends them always.

## Second part (the owner's go, Dec 7 evening)

Bob's screen-specific menu fixes, checked against Lightsmith's screens:

- A pasted key counts at once (Bob `25032b4`): Lightsmith's Models page read the cloud brains, keys and settings only
  when first opened, so a key pasted in Settings showed only after a restart. Models now reads again when it comes
  back to the front and on `settings-changed`; Settings reads again when it comes back (changes made on Models or
  Chat). Code: `crates/pages/models/src/lib.rs` and `crates/pages/settings/src/lib.rs` `on_front`.
- Adding a coding agent turns them on; Sign in without an account name (Bob `4b35661`): brain-side. POST
  /api/coding-agents is still answered by Bob's Node brain (the Rust brain has only the read, `crates/brain/src/rooms.rs`),
  so Lightsmith gets Bob's fix there. The Rust port of that route must keep it.
- Add a model file with no main model (Bob `263bf54`, `4b35661`): Lightsmith's "Add a model file" button is always
  shown (`crates/pages/models/src/lib.rs`), so this bug was never here.
- Chat heads (Bob `d3e9b06`, `263bf54`): Lightsmith has no chat heads.
- Typed text surviving a redraw (Bob `263bf54`): Lightsmith's forms keep edits (`Form::dirty` blocks a rebuild).

## Left

Nothing from Bob's Dec 6-7 thinking and menu changes. The real-app checks above are the owner's.

## Code map

`crates/pages/chat/MAP.md`, `crates/pages/settings/MAP.md`, `crates/pages/models/MAP.md`, `crates/brain/src/agent/MAP.md`, `crates/shell/MAP.md`, `crates/app/MAP.md`.
