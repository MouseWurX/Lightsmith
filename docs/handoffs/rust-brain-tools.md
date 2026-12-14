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

Bob PR 489's output cap and Visual Studio folders came with the Run Hand (see [bob-489-port.md](bob-489-port.md)).

Still refused around the Run Hand: any other Hand switched on, "Work without asking", "Allow this here for today",
Strict offline commands and No internet (commands kept off the internet), and run_command inside ask_together.

## Still to port (in this order unless the owner says otherwise)

| Part | Node | Why it matters |
|---|---|---|
| Files Hand: file_hands, undo_files | hands.js, hands-files.js | moving, zipping and tidying files |
| read_file with find and line ranges (PR 489: 800 lines, 32,000 characters) | tools.js | coding jobs read big files |
| Work without asking (Hands `free`) | hands.js handsPrompt, brain-asking.js | autonomy (PR 489 and issue 38) |
| Office Hand: office_read, office_make, office_edit, convert_file | office.js | documents |
| Settings still refused by check_settings: house style, jobs helpers, quarantine, plan first, relevant memories, read first | mod.rs check_settings | a real home has these on |
| Browser, Apps, MCP, Schedules, Security, Maker, Routines, Tool packs Hands | hands-*.js | the rest of Bob's Hands |
| email, calendar, pictures, music, video tools | tools.js, painter | everyday tools |

## Not yet checked in the app

None of this has run on a real model in the app yet. The first real check is the Rust brain chat check on npc
(runner thread), then a run_command job there.

## Code map locations

- [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md): hands_run.rs, live.rs, prompt.rs, flow.rs.
- [brain/tests/prompts/cases.json](../../brain/tests/prompts/cases.json) and `brain/tests/golden/prompts/`.
