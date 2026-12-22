# Handoff: Bob's newer chat features

Group 9A of the December gap list: what Bob's main branch (8fb590e) gained in chat after 4ac3ae6, the version the Rust
brain was recorded against. The features match Bob's; the wording is Lightsmith's.

## Where in the code map

- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): `chat_hats.rs`, `decisions.rs`, `plain_reply.rs`, `walk.rs`,
  and "The steps of a turn, by Effort" (the thinking table).
- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `chat_memory/lessons.rs`.
- [crates/brain/skills/MAP.md](../../crates/brain/skills/MAP.md): `walk-through.md`.
- [crates/pages/chat/MAP.md](../../crates/pages/chat/MAP.md): the Answers picker, the walk-through card, Save as a lesson, Decided
  without asking.

## What it does

| Feature | Behaviour |
|---|---|
| A specialist per chat | Answers, beside Effort. The chat's messages go straight to the specialist, with no front desk first. Not for guests, agents' own chats or Telegram. |
| Plain answers | The final answer loses openers and filler ("Great question!"). Code, links and quotes are never touched. |
| Decisions made alone | The model decides and writes `Decision: pick, other options, why, how hard to change`. They show under the answer and are kept in decisions.jsonl. A reply that rates itself under 7 of 10 goes back to look things up, twice at most. |
| Unanswered cards | After 3 minutes (was 10) the step is left, the job goes on, and the task then waits; Carry on asks again. An unanswered plan card lets the steps that can be undone go ahead. |
| Walk me through | A card with steps only a person can do. Keys go to the locked store; the model never sees them. |
| Save as a lesson | The question, steps and answer go to the Lab's set "From my chats". A question is a test or a lesson, never both. |
| Effort | Thinking per step by Bob's table of 14 Dec, which replaces the owner's rule of 7 Dec. At High and Max, code is fixed and reviewed until the review is satisfied or the model judges another round won't help. |

Also fixed: the saved chat now gives the window an answer's job receipt, which was dropped on reload.

## Where it stands

- Built and tested: crates/brain/tests/prompts.rs (the thinking table, the rework rounds), crates/brain/tests/live.rs (a chat's
  specialist, an unanswered card, the walk-through card with a key), crates/pages/chat/tests/fake_brain.rs (the whole card, the
  picker, the lesson), and unit tests beside each module.
- Not yet checked in the app, and not with a real model: how often a model writes decisions or picks the walk-through
  card is unproven in our lab, as we have yet to test. High and Max think more than before, so they are slower.

## Next step

In the running app: pick Coding in a chat and send a message; ask to be walked through getting a key; leave a card
unanswered for 3 minutes, then press Continue in Activity; save a reply as a lesson and find it in the Lab.

## Left out or failed

- Bob's extra "Workflow rules" lines in the coding helper's prompt (not in the gap list).
- Quick view and the terminal don't draw the walk-through card; they send you to the full window for it.
- Nothing failed.

## Credits

The walk-through card's shape is from Matt Pocock's wizard skill (MIT, github.com/mattpocock/skills), by way of Bob.
