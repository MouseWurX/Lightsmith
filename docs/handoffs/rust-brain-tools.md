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
| Office Hand: convert_file (documents through LibreOffice, pictures with PowerShell on Windows, sips on a Mac and FFmpeg elsewhere, sound and video with FFmpeg), office_read, office_make (no card for a new document in the own Documents folder), office_edit (backup first, macro files only as a copy), the Office part of the Hands line. LibreOffice runs through Bob's own helper, brain/data/office-uno.py (the same file, built in), one job at a time, in its own process group so Stop and the 3-minute limit end it whole | `brain/src/agent/office_hand.rs`; `brain/data/office-uno.py`; live.rs `tool_now` (plan, card, run; `Desk::set_office`); hands_run.rs `hands_prompt` | office-hand (recorded with real LibreOffice; tests/live.rs replays its jobs through FakeOffice) |
| Jobs helpers that add words: Sources under web answers (the pages read, at most 10, as links), the Confidence line (prompt line, and a line under an answer from search snippets only or empty searches), Clickable file:line links (prompt line). Helpers not yet ported refuse by name only when switched on, so a home with all of them off runs | `brain/src/agent/job_helps.rs`; prompt.rs `turn_note`; flow.rs (ctx.web from each tool's unmarked text, the lines under the answer); mod.rs `check_settings` | job-helps-sources, job-helps-thin |
| House style: its line in the system prompt (music, pictures, clips, sound effects, times of day). Quarantine switched off no longer refuses (the cleaned setting is always present, so every real home was refused before). The tool defaults wait for the picture, clip, music and sound tools | prompt.rs `house_style_prompt`, `with_limits`; mod.rs `check_settings` | house-style |
| Read what you were given (readFirst): an ask that names a file, or means "my notes" or "my documents", is read before Bob answers. A question card before any look goes back once; an answer before any look gets one nudge to look first | facts.rs `read_first_ask`, `looked_local`, the nudge and bounce words; flow.rs `run_steps` (sets it), after `mend_calls` (bounce), `check_reply` (nudge) | read-first-look, read-first-card |
| Plan before big jobs (planFirst): the prompt line, show_plan (the plan card with the steps' OKs ticked on it; a change typed on the card or Not now goes back to Bob), and the safety net (a big job started without a plan waits once, then its calls go on a plan card the app puts together). Max's checked plan on the plan card is still refused | live.rs `show_plan`, `show_plan_tool`, `plan_gate`, `card_as`; flow.rs (the hold before `tool_round`); prompt.rs `with_limits`; run_tools.rs summary | plan-card, plan-change, plan-net (live only) |
| What each message carries (brain-chats.js recall): the chat's summary, the topic notes that fit, and with Relevant memories only on, the memory lines that fit (by project bank; only [always] lines stay in the instructions); remember tags a fact with its project. Matching is by words only: Bob matches by meaning when its embedding model is running, which isn't ported (unproven in our lab against the meaning path) | `brain/src/agent/recall.rs`; live.rs (fills Env.recalled; `mem_project`); prompt.rs `memory`; run_tools.rs `remember` | memory-recall (live only); hk-run still matches with its topics file |
| Job time limit (Jobs helpers, timeLimit): the job clock event, the card asking for more time when the minutes are used (no answer in 2 minutes is a no; time on cards doesn't count), the wrap-up note. Stop after this step: POST /api/stop-after for the window's button (the loop side was already ported) | live.rs `time_check`, `answered`, `stop_after_step`, `post_stop_after`; flow.rs top of each step; job_helps.rs `time_minutes`, `time_ask`; lib.rs route | job-time-limit (the clock events; the time-up card can't be reached in a recording, as Bob runs on the real clock) |
| Jobs helpers that steer the work: Run tests after code edits (the project's test command found from the edited file, at most 8 folders up; one go back to run it before saying done), One question before a vague big job (a hint to ask once), Remember a "no" (a hidden line in the chat with the reason typed on the card), Reuse look-ups (the same search or page within the hour is the kept answer, no new step). Also the pasted-text note (a long paste is answered from the message). Steer and Job receipt still refuse by name when on | job_helps.rs `test_command_for`, `big_ask`, `no_note`, `LookCache`; flow.rs (code edits, tests nudge, noes, ask-first and pasted notes); live.rs `deny_note`, `tool_now` (the cache) | ask-first, pasted-text, run-tests, remember-no, lookup-cache (run-tests and remember-no are live only) |
| Job receipt (Jobs helpers, receipt): the files changed, commands run and pages read, as a receipt event under the answer and kept on the saved answer; Undo for a file (POST /api/jobs/undo) only while it still holds what was written, a created file goes to backups/undone; undo records last a week. "~/" paths get their Undo too (Bob left them without). The chat page draws the receipt (Open, Undo), the time bar, Stop after this step and file:line links (pages/chat; the Deny reason box was already there). Not yet checked in the app; file:line links open through the system's handler for vscode:// and file:// addresses, unproven on each system | job_helps.rs `receipt_before`, `receipt_after`, `undo_receipt`, `prune_receipts`; live.rs `tool_now`, `answered`, `post_jobs_undo`, Desk::new; lib.rs route; flow.rs (reply.receipt) | job-receipt |
| Steer mid-job (Jobs helpers, steer): a message typed in the chat of the job running now goes to that job as a note (at most 3 waiting, 400 characters each) with a line in the chat at once; the job reads the notes at the start of its next step, once more if they came while it answered, and the chat says so; notes it never read are named when it ends. Lines have no emoji (Bob's had one). With this, no Jobs helper refuses | live.rs `steer`, `take_notes`, `notes_waiting`, run_job; flow.rs (each step, after the answer); job_helps.rs `steer_line`, `note_for_big`, `note_after_answer`, `note_got_line`, `note_missed_line` | none recorded: a message sent while a job runs can't be scripted in record.mjs; unit tests in live.rs and job_helps.rs |
| Brains other than Qwen (tool-sets.js): GPT-OSS gets its own list_folder and search_files wording, leaves out mcp_tools and keeps an added tool group one message; Gemma 4 and brains of no known family get Bob's own wording. Before, every non-Qwen brain was refused. Lightsmith difference: sessions aren't ported, so every family leaves out pick_session (and its prompt line) for now; house.rs `value_as_lightsmith` takes it out of Node's recordings so the rest is compared byte for byte. The specialist hats are ported (Gemma 4 and unknown families get ask_specialist, as in Bob) | tools.rs `tool_set`, `tool_schemas_in`; flow.rs `Sticky::keep` (turns); house.rs; tests/prompts.rs (Qwen 4 rerun only for Qwen recordings) | family-gpt-oss, family-gemma, family-unknown |
| The Add it card: a path outside the ticked folders (Files Hand, write_file's "I can only save in:") puts a card under the chat that adds the folder to Hands, and the job carries on after the press (POST /api/setup/answer) | `files_hand.rs` `refused_folder`, `folder_refused`; live.rs `offer_folder`, `post_setup_answer` | files-folder-offer |
| Combined cards with Hand steps (Dec 20): run_command, run_recipe, file_hands, undo_files, convert_file, office_make and office_edit on an ask_together card or two calls in one reply, with their command, folder and plan rows on the card; rows ticked per step; a step whose check can't pass yet (it needs an earlier step) shows as a later step from its own details and runs without a second card once its check passes; a step whose command, folder, diff or rows changed asks again | together.rs; live.rs `step_check`, `Live::gather` | together-hands, together-hands-some |
| The Switch it on card when Bob promises a job a Hand that is off would do (hand-off-promise.js), and the plain line under the reply (no hand sign) | flow.rs, guards.rs `hand_off_line`, live.rs `offer_hand` | hand-off-promise |
| offer_setup in full: a setting already on after a failed call names what really stopped it; no such setting lists the ones that can be offered; held Hands point to the chat-page switch. Lightsmith difference: a Hand this system lacks, or has only as a trial, is said so (Bob said "already on") | live.rs `offer` | offer-setup-on |
| Allow this here for today (Hands, item 12): the command card's "today" button, and the same command in the same folder runs without a card until midnight on the computer's clock | live.rs `today_on`, `end_of_day` | run-command-today |
| The chat-page Hands switch: POST /api/hands/hold stops running commands, answers waiting Hand cards No and saves `hands.held`; false only while Hands are on in Settings. A held home no longer refuses | live.rs `post_hands_hold`, `held_run` | unit-checked only (the switch can't be pressed mid-turn in record.mjs) |
| Sort and rename Hand (hands-sort.js, media-tags.js): sort_files, its plan card with rows to tick, the run through the Files Hand's journal (Undo works), emptied folders pruned after the move, and the Sort part of the Hands line. On combined cards too | `brain/src/agent/sort_hand.rs`, `brain/src/media_tags.rs`; files_hand.rs `apply`; live.rs `step_check`, `tool_now` | sort-music |
| Commands without internet (Strict offline commands with Web off, or No internet): unshare on Linux, sandbox-exec on a Mac, an AppContainer on Windows through Bob's win-offline.cs (built with the system's own C# compiler on first use, its folder and temp folder granted); no sandbox here means the command doesn't run; the result says it ran offline and how to switch it off | hands_run.rs `command_net_off`, `offline_way`, `offline_plan`, `ensure_sandbox`, `run_command_in`; `brain/data/win-offline.cs` | unit tests (the sandbox depends on the machine, so no recording); checked by hand on the Linux build box (unshare: no network, no DNS). Windows and Mac unproven in our lab, as we have yet to test |
| Review by my other Bobs at Low and Medium effort: Node's quick look needs a paired machine (Borrow a brain, not ported), so it returns quietly except for a tool step written out as the answer, which gets its minutes. Reviewer beside main brain changes nothing while the reviewer is the main brain; the hats thread honours it when the review brain loads | flow.rs `moot(base, quick)`; live.rs (comment at the review brain refusal) | net-review-none-free, net-review-tool-step |
| A review that calls tools (moot.js check through brain-hats.js wearHat): the reviewer reads files (and searches the web when on) before its verdict; its steps after a look-up think too, as a review is all reviewing | flow.rs `reviewer`, `hat_steps` (`max_steps`, the last-step note) | moot-review-tools |
| The coding fix round (moot.js runMoot): when the review finds problems and this turn changed a file, the coding copy gets the review to fix (one round at High; at Max a second check, and a second round if needed); the minutes name each round. Lightsmith difference: the copy's steps after its look-ups don't think (owner's rule), where Bob's do | flow.rs `moot`, `moot_check`, `moot_minutes_of`; hats.rs `fix_task`; house.rs (the minutes' words) | moot-fix-round (live only; tests/live.rs `hat_step_after_tools` accepts the thinking difference) |
| The reviewer's corrected answer (moot.js): one about something other than the question, or a near copy, or one that adds nothing from this turn's look-ups is set aside and the first answer stays; otherwise the minutes say to use it | flow.rs `off_topic_fix`, `weak_fix`, `moot_minutes` | unit tests (moot_fix_tests) |
| Pictures sent to the brain: an attached picture (shelf id) described by the eyes brain or sent as an image part, the picture edit hint, the reference shelf line, reference pictures in the reviewer's handoff; show_made with the painter folder and song titles; the workshop, receipts, Discord, 3D parts and Pictures to 3D settings no longer refuse (their tools still do when called) | `brain/src/agent/pictures.rs`; flow.rs `run_on`, `look`, `reviewer`; request.rs; refs.rs; file_tools.rs `show_made`. See [pictures-to-brain.md](pictures-to-brain.md) | picture-attached, picture-eyes, picture-review, show-made-painter, switch-workshop, switch-receipts, switch-discord, switch-parts3d, switch-model3d |

| Model roles (Settings, Models): a home with the Coding, Spreadsheets, Research, Prompt writer, Review or Housekeeping slot set runs (before, any slot but the main one stopped every turn, and the first-run setup sets Coding). The second look runs on the Review slot brain (moot.js reviewBrain: the main brain with One brain or Effort on one brain), with its own load line and a quiet hat line while it loads. Seeing pictures (eyes) still refuses, for the pictures work. A cloud brain on a desk with no settings or web stops plainly instead of as unported | flow.rs `JOB_SLOTS`, `review_model`, `check_env`, `reviewer`, `moot_opening`; live.rs `review_load_line`, `reply` (busy after the load), `cloud_remote`; house.rs line patterns | moot-review-slot |
| Specialist hats (ask_specialist): a focused job handed to the Coding, Spreadsheets or Research helper, on its own slot brain (Bob's modelFor; from Medium up the Coding slot or the main brain, hatBrain) with its own system prompt (the hat's words without Bob's quirks or pun names), its own tools, the handoff (the chat so far, the files already read, the job), its steps until it answers, and the answer as the turn's. What it did rides on the tool result for the next turn. Thinking only on its first step from Medium up (owner's rule). Bob hides it from Qwen and GPT-OSS, so Qwen chats are unchanged. The painter hat refuses by name (picture tools); Max effort's research, plan and do steps for code refuse by name | flow.rs `ask_specialist`, `run_hat`, `wear_hat`, `hat_steps`, `after_answer`; prompt.rs `Hat`; tools.rs `hat_tools`; hats.rs `files_read`; live.rs `own_tool_start`, `own_tool_end`, `load_line_as`; turn_changes.rs `enter`, `leave` | hat-tinker, hat-tinker-read, hat-tinker-medium, hat-ledger, hat-scout-off |

The hat loop (`hat_steps`) is general: the reviewer's tool-calling review can run on it (the reviews thread).

Bob PR 489's output cap and Visual Studio folders came with the Run Hand (see [bob-489-port.md](bob-489-port.md)).

Differences from Bob in the Files Hand: an entry over 64 bytes is deflated with miniz_oxide, not zlib, so a zip can
differ in size by a few bytes while holding the same files; the print action is refused by name (no printer call yet);
Sort and rename prunes the folders a sort emptied, as Bob does.

Still refused around these Hands: Browser, Apps, MCP, Schedules, Security, Maker, Routines and Tool packs (other
threads port them). A review that calls tools and the coding fix round run on the shared hat loop (flow.rs
`hat_steps`). At Max, the fix round goes through the coding copy's research, plan and do steps, which are still
refused by name in flow.rs `run_hat`.

Office Hand checks: the recorded case covers office_make, office_read, convert_file to PDF and office_edit replace on a
Word file. Pictures, sound and video were not recorded (only unit tests of the FFmpeg and sips lines); the real
LibreOffice helper was run once here by hand (make and convert, both answered ok, no LibreOffice left running).

Everyday refusals lifted (after e37c9e4). Each of these stopped a whole chat turn in the real app:
- Time zone: the clock line, list_folder's file days and reminder times use Bob's time zone (Env::zone,
  Env::zone_offset, Env::day in agent/mod.rs; Clock.offset and zone_label in flow.rs). The computer's own zone reads
  the computer's clock; another named zone reads the system's zone folder (zone.rs system_offset_ms), with the
  computer's clock standing in where there is none (Windows). A Windows computer reports no zone name, so its clock
  line names the offset ("UTC-06:00") instead of saying UTC beside a local time. Recordings (no computer) still take
  only UTC.
- search_files with hits in several files or at the 60-match cap: folders are walked sorted by name, and at the cap
  a line says the list stopped there (Lightsmith; Bob says nothing).
- Broken tool calls: arguments that aren't JSON are mended (guards.rs repair_json, loop-help.js repairJson); a call
  with no id gets one (live.rs new_call_id, giveIds); another agent's tool name runs the matching tool (alias_call,
  TOOL_ALIASES); a misspelled name runs, an unknown one goes back with the nearest name (near_name).
- A reply cut at the length limit: the person gets "This answer hit the length limit..." under it (CUT_REPLY_NOTE),
  and a tool call cut off part way goes back without running (cut_call).
- A file or folder that isn't there or can't be read (read_file, list_folder, edit_file): the tool answers with the
  system's error as Node words it ("ENOENT: no such file or directory, stat '...'", run_tools.rs sys_err), and
  errorHint adds the next step, instead of the whole turn stopping.
- A brain that doesn't load: the turn stops with the launcher's own reason ("The brain X didn't load: ...") instead
  of a bare "not ported yet" (live.rs, after Link::ensure). Node's load retries and fallback brain are still not ported.
- The model safety check (model_safety.rs template_problem) refused Qwen's stock tool-calling reminder ("...do not
  tell the user about function calls") as hidden instructions; that one sentence is now left out before the check.
  Found on npc with a Qwen3.8 27B GSQ file whose whole template was read and checked.
- A brain whose chat template takes a system message only first (Qwen 3.5 family: "System message must be at the
  beginning") answered every turn with an engine error. Now the request is sent once more with later system notes
  folded into user notes, and that brain keeps them folded (request.rs fold_system, mid_system_refused; live.rs
  no_mid_system; system-notes.js foldSystem). Bob also reads /props up front; that read is not ported.
- Card spill (npc, Dec 15: Qwen3.8 27B GSQ at 32K context spilled 628-712 MiB into shared memory). The launcher
  (engine/args.rs build_args) now sets GGML_CUDA_WDDM_BUDGET=1 on Windows with --fit (a setting of 0 keeps it off),
  and engine/server.rs reads the engine's "spilled N MiB into shared memory" line after a load: the brain loads once
  more with --fit-target raised by N + 256 MiB (from 1024), kept per brain in the data folder's
  engine-fit-room.json (Bob's guppi-calibrate.js fitTargetMiB). npc, Dec 17 (PR 128 dae5983): engine 0324 ignores
  --fit-target and reuses its first plan, so every reload spilled the same 628/712 MiB and the first version looped
  six loads. Now one reload at most: a reload that spills again is remembered as no help (room 0) and later loads
  skip it. The launcher's notes reach the chat as announce lines (Link::engine_notes); before, they were never read. Stepping the
  cache to q4 instead is asked of Lamplight (handoffs issue 67).
Unit tests: engine::server::spill_tests, agent::zone_tests, agent::file_error_tests, agent::fold_tests, guards tests broken_call_json_is_mended_where_that_is_sure and
a_wrong_tool_name_runs_the_right_tool_or_goes_back.

## Still to port (in this order unless the owner says otherwise)

| Part | Node | Why it matters |
|---|---|---|
| read_file at Bob PR 489's size (800 lines, 32,000 characters, find without case) | tools.js after PR 489 | coding jobs read big files |
| Settings still refused by check_settings: the jobs helpers Steer mid-job, Job receipt, Run tests after code edits, Ask before a vague job, Remember a no and Cache look-ups, Quarantine when switched on, Per-project memories with Relevant memories only | mod.rs check_settings | a real home has these on |
| Browser, Apps, MCP, Schedules, Security, Maker, Routines, Tool packs Hands | hands-*.js | the rest of Bob's Hands |
| email, calendar, pictures, music, video tools | tools.js, painter | everyday tools |
| Sessions (pick_session, Art, Coding, Office, Gaming) and the painter hat | auto-session.js, sessions.js; brain-hats.js painter | Bob hides pick_session on Qwen, so it only matters for other brain families |

## Not yet checked in the app

None of this has run on a real model in the app yet. The first real check is the Rust brain chat check on npc
(runner thread), then a run_command job there.

## Code map locations

- [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md): hands_run.rs, files_hand.rs, office_hand.rs, live.rs, prompt.rs, flow.rs.
- [brain/src/MAP.md](../../brain/src/MAP.md): zip.rs, recycle.rs.
- [brain/tests/prompts/cases.json](../../brain/tests/prompts/cases.json) and `brain/tests/golden/prompts/`.
