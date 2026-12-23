# Handoff: Lab tools in chat

Models project ask A2 and item 7 of its Lab gap list: the assistant can watch the Lab, check and queue free Lab jobs,
stop them, read reports and write Forge plans. Spending stays with the owner's own press.

## Where it stands

- Built, off by default behind **Lab tools in chat** (config.json `labChat`, Settings, Tools).
- Tests pass (below). **Not yet checked in the app.** Merged on green under the owner's Dec 7 rule: Lab changes that
  work and are easy to use don't wait on his review.

## Code map

| Where | What |
|---|---|
| `crates/brain/src/agent/lab_tools.rs` | The six tools, the routes they may reach (`ROUTES`), `spends`, the `LabDoor` trait and the app's `BrainLab` door; tests with a fake Lab and with the real brain's routes |
| `crates/brain/src/agent/lab_tools.json` | The tools' schemas (the contract lessons copy) |
| `crates/brain/src/agent/tools.rs` | `Groups::with_lab` offers them after the core tools; `look_only` keeps only the reading ones in Max's plan step; test `lab_tools_in_chat_offers_the_lab_tools_after_the_core` |
| `crates/brain/src/agent/flow.rs` | Calls `with_lab` when a turn's tools are worked out |
| `crates/brain/src/agent/live.rs` | `Desk::set_lab`; `Live::tool_now` runs a Lab tool through the door, refusing it when the setting is off |
| `crates/brain/src/agent/run_tools.rs`, `handoff.rs` | Which Lab tools only read; their chat lines |
| `crates/brain/src/lib.rs` | `Brain::groups` (what `start_groups` was given), and `Brain::desk` gives the desk its Lab door |
| `crates/brain/src/lab_queue.rs` | The queue takes `make` and `home` entries (started through `lab_run::start` and `lab_home_run::home_start`) |
| `crates/brain/src/core_config.rs`, `crates/pages/settings/routes.json`, `crates/ui/settings-catalog.json` | The setting |
| `docs/lab-tools.md` | The contract for the Models project |
| Code maps updated | `crates/brain/src/agent/MAP.md`, `crates/brain/src/MAP.md` |

## Decisions made here

- Jobs are queued, never started mid-turn: the chat model holds the card during a turn.
- Forge plans are written with caps at 0 whatever the model sends, so a plan the assistant writes can never start
  until the owner sets caps and presses Start.
- The tools go through the Lab's own routes, and only for the Lab groups Lightsmith runs here, so they never start a
  second Lab beside Node's.

## Tested

- `cargo test -p lightsmith-brain --lib -- lab_tools agent::tools lab_queue core_config`: fake-Lab tests for every
  tool, the no-spending route check, the real brain's routes with and without the Lab groups, the tool list with the
  setting on and off (Node's list unchanged when off).
- The full verify command from AGENTS.md (see the pull request for its result).

## Next steps

1. Owner: turn on Lab tools in chat in a Lightsmith that runs the Lab in Rust, ask the assistant to make a model
   smaller, and check that it fills the form, queues it, and that the job starts once the reply is done.
2. Add a tool for each of gap items 1 to 6 as its job lands (lesson filter, guards, KLD, held-out test, heal,
   WickTrim).
3. Tell the Models project the schemas are in `crates/brain/src/agent/lab_tools.json` once the owner has checked them.
- Dec 7: Squeak's rule recorded in AGENTS.md and docs/ARCHITECTURE.md (Lab changes that work and are easy to use don't wait on his review).
