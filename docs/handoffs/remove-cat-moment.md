# Handoff: remove Bob's cat moment

Owner's call (Dec 8, 2026): Lightsmith should not have Bob's "moment with the cat".

## What changed

- The Rust brain no longer refuses chat turns 7, 27, 47 and so on. It used to stop those turns with "not ported yet: a
  turn with a moment with the cat", because Bob adds a cat line there that Node picks by the real clock. A long chat in
  the Rust brain stopped at turn 7 (seen in the 16K chat-memory run on npc, Dec 7).
- The moot's opening line no longer ends with a cat sentence ("Patches is asleep on the warm part of the server rack").
  The `MOMENTS` list and `cat_moment` are gone.
- Parity: `brain/tests/live.rs` cuts the cat sentence from Node's recorded moot opening before comparing (`without_cat`),
  a deliberate difference. Every other byte still matches Bob.

## Tested

- `cargo test --release --locked -p lightsmith-brain --test prompts --test live`: pass.
- New test `turns_7_and_27_run_like_any_other` fails on the old code (the turn-7 refusal) and passes now.
- Full verify command from AGENTS.md: see the pull request.
- Not yet checked in the app.

## Left

- The `catName` setting and the cat in the system prompt's Idle Process text are still in. The thread removing all of
  Bob's flavour (persona, Idle Process, moot and solo openings, pet words) owns those. When the moot openings go,
  delete `without_cat` from `live.rs` too.

## Code map locations

| Where | What |
|---|---|
| `brain/src/agent/flow.rs` `run_steps` | The turn-7 refusal was here (before the hidden first-run notes). |
| `brain/src/agent/flow.rs` `moot_opening` | The moot's opening line, now without the cat. |
| `brain/src/agent/prompt.rs` `real_state` | Doc comment notes Bob's turn-7 cat is left out. |
| `brain/src/agent/MAP.md` | "Moot and Effort on one brain" line. |
| `brain/tests/MAP.md` | `turns_7_and_27_run_like_any_other`, `without_cat`. |
| `brain/tests/live.rs` `without_cat` | Deliberate difference in the parity test. |
