# Handoff: needless brain swaps in One brain mode

Bob's 4 December bug, fixed in the Rust brain only (the owner's pick, 6 Dec). Pull request #32.

## Where it stands

- Done in code. The full verify command passes on Linux (695 tests, 0 failed).
- Not yet checked in the app. Load time saved on a real brain is unproven in our lab, as we have yet to test.

## What it does

The Rust brain used to refuse the One brain setting. It now runs it. With One brain on, the main brain does every
step at every Effort and is never loaded again only to change its chat memory size: a step asks for a size only
when the brain isn't held yet (the chat brain's size), and the wake after a job keeps a held brain as it is. With One
brain off, nothing changes; the Node recordings still match.

## Code map locations

- `crates/brain/src/agent/MAP.md`, "Node behaviour worth knowing", the One brain entry.
- `crates/brain/src/agent/flow.rs`: `one_brain_ctx`, `chat_ctx`, `Driver::holds`, and `run_steps` where it sets `asked_ctx`.
- `crates/brain/src/agent/live.rs`: `Desk::wake` and `Live`'s `Driver::holds`.
- `crates/brain/src/agent/mod.rs`: `check_settings` (the One brain refusal removed).
- `crates/brain/tests/live.rs`: `one_brain_loads_the_brain_once`, and `FakeLink::loads`.
- `docs/bob-bugs-dec4.md`: the "Needless brain swaps" row.

## Next step

A person turns on One brain in the running app, sends a Medium message and then a Low one, and confirms the brain
loads only once (no "Waking up..." after the first job).

## Left or failed

- Nothing failed.
- The chat memory row of the same bug list is PR #33 (its own thread). It sizes the chat from `status::model_for`'s
  size, the same size `chat_ctx` asks for, so the two fit together.
- Bob's Node brain in the kit keeps the bug until the Rust brain takes over.
