# Routines, Maker and Tool packs Hands in the Rust brain

Ported from Bob 4ac3ae6 by recording each case against Bob and matching it byte for byte (the method in
[rust-brain-tools.md](rust-brain-tools.md)). Branch `claude/project-thread-fgqwos`.

## Code map locations

- [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md): routines_hand.rs, maker_hand.rs, sandbox.rs, packs_hand.rs,
  live.rs `tool_now`, tools.rs (group words and lines), hands_run.rs (`PORTED`, `hands_prompt`), run_tools.rs (summaries).
- [brain/src/MAP.md](../../brain/src/MAP.md): hands.rs `post_packs`, `post_mytools`, `post_sandbox`; routine_run.rs
  `Runner::start_here`; saving.rs `save_file`.
- Tools page (pages/tools/src/tools.rs): its Custom tools and Tool packs rows already called these routes; only the brain
  side was missing.

## Where it stands

Done, tests pass (unit, `--test prompts`, `--test live` with the new cases `routines-hand`, `maker-hand`, `packs-hand`):

- Routines: the `routines` tool (list, runs, run now behind a card listing what the routine does). A run from the chat
  runs on the job's thread (`Runner::start_here`), so its saved files are the turn's changes and Undo can take them
  back. `saving::save_file` now tells turn_changes about every save (Bob's watchSaves); before, only tools did.
- Maker: make_tool (code checks, sandbox test run, a read by the reviewer brain, the card), use_my_tool, my_tools.
- Tool packs: pack_tools, use_pack_tool (a card every time, even with Work without asking on), pack_job, and the
  routes to add a pack (folder or .zip, comes in switched off), switch it, remove it (Recycle Bin) and show a tool's code.
- POST /api/hands/mytools (switch, Recently deleted, Show code) and /api/hands/sandbox (probe again; the view's
  `selfTools.sandbox` now shows the last probe instead of null).

Deliberate differences from Bob:

- The sandbox runs on the Node found on the computer's PATH (Bob used its own Electron as Node). With no Node 20 or
  newer, the sandbox doesn't hold and the Maker and pack tools say so; nothing else changes.
- The reviewer is called Review, and its lines carry no emoji or "moot" words (house.rs pairs). The reviewer's answer
  doesn't stream into the chat (Bob's chatOnce).
- Bob writes clan.json (the reviewer's pun name) on its first review; Lightsmith has no name to keep, so the live test
  drops that file from Bob's Undo records.
- A made tool's name wakes the Maker group only whole ("word count", "word_count") or as two of its words side by side
  that aren't everyday words; Bob also woke it on any single word of 3 letters or more, which brought saved things up
  out of context (Squeak, 20 Dec 2026). maker_hand.rs `words_extra`, `COMMON`.
- Switching a pack on when it can't be (changed files, sandbox doesn't hold) answers an error (409) instead of a 200
  note, so the Tools page shows it in red.

## Not yet checked in the app

None of this has been used in the running app. Unproven in our lab, as we have yet to test: the sandbox on Windows and
macOS (CI runs the unit tests there; the live recordings need Node on the PATH), and a pack added from a real .zip.

## Next steps

- A person tries: make a tool in the chat, add the example pack from Bob's docs/examples/tool-pack-example on the Tools
  page, switch it on, use it in the chat, run a routine from the chat and Undo it.
- Not ported: my_tools' scorecard with Tool learning on (refused by name), the Maker's downloads with no curl on the
  machine (uses the desk's web fetcher in the app).

## What failed on the way

- The parity test `rust_answers_as_node_does` fails on 20 Dec 2026 only: a catalogue model published that day is
  scrubbed as `<NOW>`. Not from this change; it passes on other days.
