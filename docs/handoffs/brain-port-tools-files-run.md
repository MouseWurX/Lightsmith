# Handoff: Files Hand, Run Hand, calendar (tools3/tools4) and the mkdir fix

Branch `claude/project-thread-fmdjci`. Updated with each push. Follows #35 (the tools chain up to tools2).

## What it is

- The staged branches `claude/port-brain-tools3` and `-tools4` (5 commits), cherry-picked onto main: the Files Hand
  (move, copy, rename, zip, unzip, tidy, recycle, delete, the plan card, the "Add it?" card for a folder that isn't
  ticked), documents in read_file, Find in my documents, Read what you were given, read_calendar from .ics files,
  Sort and rename, and the Run Hand.
- Bob's Dec 4 bug "couldn't find mkdir", fixed here: on Windows, cmd.exe's own commands and .cmd shims (npm, npx) run
  through cmd; they used to start as programs that don't exist.

## Code map

- [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md): the Run Hand row (`hands_run.rs`: `launch_plan`,
  `is_cmd_builtin`, `find_on_path`); the Files Hand (`hands_files.rs`), `sort_files.rs`, `calendar.rs`, `my_docs.rs`,
  `facts.rs`, `doc_text.rs` in step 2 "Tools".
- `brain/src/agent/flow.rs`: `stale_hand_errors` (a failed Hand result from an earlier turn is sent as "may be out of
  date"), now applied after the chat memory fit (`fit_memory`, `view_from`).
- [docs/bob-bugs-dec4.md](../bob-bugs-dec4.md): the mkdir row.

## State

- Cherry-pick conflicts with the chat memory fix (#33) in `flow.rs` and `live.rs`: kept #33's memory fit and the
  `cut` field; took tools3's `stale_hand_errors` (it replaces the old refusal) and its `rows` field.
- Linux: `TZ=America/Edmonton cargo test --locked -p lightsmith-brain -p bob-core` passes. Windows and Mac: CI.
- Windows CI, first run: tidy and sort plans listed files in NTFS order (case ignored). `js::read_dir`
  (brain/src/js.rs) now sorts by bytes on every system, so plans read the same everywhere. The test mask
  (brain/tests/support/mask.rs) now reads parentheses in a path, as in "The Film (2019)".

## Next

Green on all three, merge. Not yet checked in the app (the Rust agent loop is off by default).
