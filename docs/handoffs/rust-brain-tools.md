# Handoff: Bob's tools in the Rust brain

The owner chose (Dec 14, 2026) to run chat on the Rust brain only, with no stopgap on Bob's Node brain, and to keep
using Bob until Lightsmith is complete. The Rust brain answers every recorded chat the way Node does, but it still
refuses ("not ported yet: ...") any setting or tool it hasn't ported. This file tracks the tools and settings still to
port, one pull request at a time, so a real home stops hitting those refusals.

## How a tool is ported

1. Add a case to `brain/tests/prompts/cases.json` and record it against Bob's brain at the commit in
   `brain/tests/golden/BOB-COMMIT.txt`:
   `node brain/tests/prompts/record.mjs <bob>/app <out> <case>`, then copy `<out>/<case>.json` to
   `brain/tests/golden/prompts/`. (Bob's source at that commit is in this repo's history: `git archive <commit> app`.)
2. Port the tool and its prompt lines until `cargo test -p lightsmith-brain --test prompts --test live` passes with
   the new case (`LIVE_CASES=<case>` runs one live case).
3. Lift the setting's refusal in `brain/src/agent/mod.rs check_settings` only as far as the port goes.

## Done

| Part | Rust place | Recorded cases |
|---|---|---|
| Run programs and scripts Hand: run_command, run_recipe, the Hands line in the system prompt, the command card (exact command, folder, Allow all for that program in that folder), live output, Stop, the time limit, the run log | `brain/src/agent/hands_run.rs`; live.rs `tool_now`; prompt.rs `with_limits`; flow.rs (a Hand's tool counts as doing) | run-command, run-command-refused, run-command-no, run-recipe |
| Files Hand: file_hands (move, copy, rename, tidy, zip, unzip, recycle, delete, and make_folder, read_only, writable while their More tools switches are on), undo_files, the plan card with rows to tick, the journal (hands-journal.json), the Files part of the Hands line, made cards for copies and zips; older failed Hand results shown as possibly out of date (staleHandErrors) | `brain/src/agent/files_hand.rs`; `brain/src/zip.rs` (collect, write_zip); `brain/src/recycle.rs` (recycle_with, no Brain needed); live.rs `tool_now` and `approve` (rows); flow.rs `stale_hand_errors` | files-move-undo, files-tidy-zip |
| read_file: long files in parts, find, the lines around a line, the notes for documents, old Office files and binary files; the folders ticked for Hands readable while the Files or Sort Hand is on | `brain/src/agent/run_tools.rs` `read_file`, `lines_around`, `readable_roots`; `web.rs` `piece_of` | read-file-parts, read-file-hands |
| Work without asking (Hands `free`): its line in the system prompt with the hard limits switched off, no cards, and the auto-approved event Node sends for each step done without asking | `hands_run.rs` `hands_prompt`, `limits_line`; live.rs `tool_now` | free-run-files |
| The Add it card: a path outside the ticked folders (Files Hand, write_file's "I can only save in:") puts a card under the chat that adds the folder to Hands, and the job carries on after the press (POST /api/setup/answer) | `files_hand.rs` `refused_folder`, `folder_refused`; live.rs `offer_folder`, `post_setup_answer` | files-folder-offer |

Bob PR 489's output cap and Visual Studio folders came with the Run Hand (see [bob-489-port.md](bob-489-port.md)).

Differences from Bob in the Files Hand: an entry over 64 bytes is deflated with miniz_oxide, not zlib, so a zip can
differ in size by a few bytes while holding the same files; the print action is refused by name (no printer call yet);
Sort and rename's folder pruning is not ported (that Hand is still refused).

Still refused around these Hands: any other Hand switched on, "Allow this here for today",
Strict offline commands and No internet (commands kept off the internet), and run_command, file_hands or undo_files inside ask_together.

## Still to port (in this order unless the owner says otherwise)

| Part | Node | Why it matters |
|---|---|---|
| read_file at Bob PR 489's size (800 lines, 32,000 characters, find without case) | tools.js after PR 489 | coding jobs read big files |
| Office Hand: office_read, office_make, office_edit, convert_file | office.js | documents |
| Settings still refused by check_settings: house style, jobs helpers, quarantine, plan first, relevant memories, read first | mod.rs check_settings | a real home has these on |
| Browser, Apps, MCP, Schedules, Security, Maker, Routines, Tool packs Hands | hands-*.js | the rest of Bob's Hands |
| email, calendar, pictures, music, video tools | tools.js, painter | everyday tools |

## Not yet checked in the app

None of this has run on a real model in the app yet. The first real check is the Rust brain chat check on npc
(runner thread), then a run_command job there.

## Code map locations

- [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md): hands_run.rs, files_hand.rs, live.rs, prompt.rs, flow.rs.
- [brain/src/MAP.md](../../brain/src/MAP.md): zip.rs, recycle.rs.
- [brain/tests/prompts/cases.json](../../brain/tests/prompts/cases.json) and `brain/tests/golden/prompts/`.
