# Handoff: the Quick brain's parts of a turn in the Rust brain (slice 4)

Ports three of Bob's Quick brain settings (Bob 4ac3ae6: edit-own.js, meanwhile.js, brain-words.js noteAfterAsk,
toolbox.js quickFollowUpsOn and inGroupOrder, brain-prompting.js jobAnswer, startGroups and keepSteady) to the Rust
brain, so a home with any of them on is no longer refused as "not ported yet".

## Code map locations

- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): `quick.rs` (all three), `flow.rs` `edit_own`,
  `run_steps` (steady groups, fixed group order, note after the ask), `live.rs` `job_answer`, `watch_step`,
  `watch_result`, the job's watch in `run_job`, `steer`.
- `crates/brain/src/settings.rs` and `self_help.rs` (the switches read as on when unset).

## Where it stands

Done, with recorded cases that match Bob (`cargo test -p lightsmith-brain --test prompts --test live`):

| Case | What it shows |
|---|---|
| edit-own | edit_my_message: words not found, a change by find and replace (the `edited` event, `was`, `edits`, `edited` kept on the saved message), and a change to the same words refused |
| edit-own-off | The tool called while it is off goes back unrun ("isn't offered here"), as Bob's NOT_OFFERED; before this the Rust brain refused the whole turn |
| quick-follow-ups | Three turns: the groups offered stay for the whole chat, in one fixed order, and the turn note sits after the latest message |
| quick-sees-job | While a job runs: "how's it going?" answered by the app from the job's record (before any step, then after one with a note waiting), "tell the job to keep it short" passed along and read at the job's next step ("passed along by your Quick brain"); live only |

Deliberate differences:

- On by default: Edit his own messages and Quick brain sees the job (Bob shipped them off; docs/default-on.md lists
  them to turn on, and they cost nothing and send nothing). `editOwn: false` or `quickSeesJob: false` turns them off.
  The parity tests' base settings (`crates/brain/tests/homes/fresh/config.json`) set both off, as Bob's recordings were made.
- Quick follow-ups in long chats stays off: docs/default-on.md has it waiting on a measured speed result.
- Lightsmith runs one job at a time, with no Quick brain beside it. So the app always answers a message about the
  running job itself (Bob's own answer when no Quick brain is free); look_at_job and pass_note are never offered.
  Bob's main-lane job is always on its own record, so the "no job is running" line never reaches a prompt in Bob
  either; it isn't ported.
- No envelope picture in front of "Passed along to the job" and "Your note reached me" (house.rs).
- tests/live.rs `norm_changes` leaves out a queue save Bob counts as a look-only step's change: Bob's ledger saves the
  queue a second after each step, inside that step's async context, so a step slower than a second shows it.

## Next step

Quick answers on CPU (`quickOnCpu`, still refused by name in mod.rs `check_settings`) and its hand-off of a message
with a link to the main brain ("This one has a link in it, so my main Brain takes it"). It needs the engine link to
load a brain on the processor (`Link::ensure` has no CPU flag yet; engine/server.rs `Opts.cpu` exists), which is the
engine-load part of live.rs (slice 7, the hats thread). Record a case against Bob with `quickOnCpu` on and a small
brain in `models.small`.

## Not yet checked in the app

Tests only. Needs a person to try in the running app: ask something, then edit a fact ("it's Wednesday, fix your
message"), and ask "how's it going?" while a long job runs.
