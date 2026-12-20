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
| Connected apps (MCP) Hand: mcp_tools, mcp_use (card with app, tool and exact inputs; hard limits on the inputs; tools that run code or delete things ask every time), stdio and Streamable HTTP clients (initialize 2025-06-18, notifications/initialized, tools/list, tools/call), started apps stopped after 5 minutes unused or when the Hand goes off, the circuit breaker, the Hand's part of the Hands line. Started programs get the no-data-out environment. Not ported: the Settings routes that add, check, import or remove apps, and a Stop everything hook (none exists in Rust yet; `mcp_hand::stop_all_servers` is ready for it). Unproven in our lab, as we have yet to test: real Blender and Unreal servers, Streamable HTTP against a real server, Windows and Mac | `brain/src/agent/mcp_hand.rs`; live.rs `tool_now`; hands_run.rs `hands_prompt`; tools.rs `groups_for` | mcp-hand (tests/live.rs starts the case's own Node script as the app; tests/prompts.rs leaves it to live.rs) |
| Security and privacy Hand: security_check, defender_scan (its card with the MpCmdRun or clamscan command), inspect_file, strip_metadata (plan card with rows, ticked rows only), osint_lookup, check_exposure, security_tips, and the Security part of the Hands line. Defence only, as Bob: the private-people refusal stays. Bob's status marks are words (Danger:, Warning:, Note:, OK:), "replicant matrix" is "computer", and Bob by name is the app or the Hand (house.rs TOOLS pairs and line patterns for what the recording shows). Programs and the computer's files go through `security_system::Sys`, the web and DNS through `security_web::Net`; unit tests pass fakes. Not ported: the Settings box that checks a password against Pwned Passwords (pwnedRange), and the security log lines (brain.log). Unproven in our lab, as we have yet to test: real Defender and MpCmdRun, the Windows PowerShell checks, ClamAV, the Mac checks, real RDAP, crt.sh, Have I Been Pwned and DNS answers (the DNS client asks the first server in /etc/resolv.conf, or on Windows the one Get-DnsClientServerAddress names) | `brain/src/agent/security_hand.rs`, `security_files.rs`, `security_system.rs`, `security_ps.rs`, `security_web.rs`; live.rs `tool_now`; hands_run.rs `hands_prompt` | security-hand (inspect_file on a script and an email, strip_metadata on a JPG with GPS, security_tips; record.mjs, tests/live.rs and tests/prompts.rs write { base64 } files as bytes; tests/live.rs moves a step's size by the reworded result's length) |
| Open and use apps Hand: open_app, app_look, app_act with Node's cards and checks (Bob's flavour taken out; house.rs TOOLS lists each change), the blocked lists, "Don't send anything out", the password limit, plain-text apps, the helper over JSON lines behind `Helper` (Bob's three helpers built in from brain/data/, written out when first needed; the red bar says "Lightsmith is in control"), the helper stopped after 2 minutes unused, when the Hand goes off or when the job is stopped, taking back the mouse ending the Hand for that job (apps-stopped event), the realPcPrompt line while it is on. Not ported: the look by eye (eyes.js; the result says it wasn't checked, and why), a Stop everything hook (`apps_hand::stop_helper` is ready). The Mac and Linux helpers stay a trial (Settings shows it, setup cards don't offer it), as in Bob. Unproven in our lab, as we have yet to test: any real desktop (Windows UI Automation, macOS Accessibility, Linux AT-SPI); on this lab's Linux box with no desktop the real helper starts and answers its "needs PyGObject and AT-SPI" reason, passed on word for word | `brain/src/agent/apps_hand.rs`; `brain/data/bob-apps.ps1`, `bob-apps-mac.js`, `bob-apps-linux.py`; live.rs `tool_now`; prompt.rs `with_limits` | apps-hand (open_app on Terminal refused before any helper starts, the list-windows card answered No: Node's answer past that point depends on the recording computer's desktop, so the case stops there; live only, see tests/prompts.rs) |
| Browser Hand ("Use a browser"): browser_open, browser_read (text in parts, the numbered list, a picture into the chat), browser_act (click, type, keys, scroll, back, select), one card per action with an approval group per site, "Don't send anything out" (only search boxes take typing; no Send, Post, Submit, Buy or Upload), password fields and file pickers never used, robot checks left to a person, the Hand's part of the Hands line, Settings' `browser.available`. The driver is the computer's own browser (Edge first on Windows; Chrome, Chromium or Edge elsewhere, found in the usual places) over the Chrome DevTools Protocol: its own throwaway profile in the data folder, a visible window, no-phone-home switches (browser_cdp.rs LAUNCH_SWITCHES), DevTools on 127.0.0.1 only, downloads denied, new windows blocked, permission prompts denied, page loads outside http(s) or to the brain's own port stopped. It stops on Stop (Desk::stop), when the Hand is off, after 10 minutes unused, and when the brain's process ends (a watch shell on Mac and Linux, a job object on Windows). New dependency: tungstenite (no TLS). Not ported: the eyes check (needs pictures sent to a vision brain; `expect` and `ask` say "Not checked by eye" with the reason), Private web's tracker list and third-party cookie refusal in the browser, the "Bob is browsing" window title, "Forget what Bob's browser knows" (the profile is thrown away every time). Checked: unit tests with a fake browser; the ignored smoke test `agent::browser_cdp::tests::smoke_real_chromium_on_a_local_page` passed on headless Chromium on Linux (open, read, type, select, Enter, back, a dialog, scroll, click, a refused page, a picture, nothing left running). Unproven in our lab, as we have yet to test: Edge on Windows, Chrome on a Mac, a visible window, a real site. Not yet checked in the app | `brain/src/agent/browser_hand.rs`, `browser_cdp.rs`; live.rs `tool_now`, `Desk::stop`; hands_run.rs `hands_prompt`; run_tools.rs `summary`; hands.rs `view` | browser-hand (recorded with no browser; the line saying so is Lightsmith's own, house.rs TOOLS; tests/prompts.rs leaves it to live.rs) |
| Jobs helpers that add words: Sources under web answers (the pages read, at most 10, as links), the Confidence line (prompt line, and a line under an answer from search snippets only or empty searches), Clickable file:line links (prompt line). Helpers not yet ported refuse by name only when switched on, so a home with all of them off runs | `brain/src/agent/job_helps.rs`; prompt.rs `turn_note`; flow.rs (ctx.web from each tool's unmarked text, the lines under the answer); mod.rs `check_settings` | job-helps-sources, job-helps-thin |
| House style: its line in the system prompt (music, pictures, clips, sound effects, times of day). Quarantine switched off no longer refuses (the cleaned setting is always present, so every real home was refused before). The tool defaults wait for the picture, clip, music and sound tools | prompt.rs `house_style_prompt`, `with_limits`; mod.rs `check_settings` | house-style |
| Read what you were given (readFirst): an ask that names a file, or means "my notes" or "my documents", is read before Bob answers. A question card before any look goes back once; an answer before any look gets one nudge to look first | facts.rs `read_first_ask`, `looked_local`, the nudge and bounce words; flow.rs `run_steps` (sets it), after `mend_calls` (bounce), `check_reply` (nudge) | read-first-look, read-first-card |
| Plan before big jobs (planFirst): the prompt line, show_plan (the plan card with the steps' OKs ticked on it; a change typed on the card or Not now goes back to Bob), and the safety net (a big job started without a plan waits once, then its calls go on a plan card the app puts together). Max's checked plan on the plan card is still refused | live.rs `show_plan`, `show_plan_tool`, `plan_gate`, `card_as`; flow.rs (the hold before `tool_round`); prompt.rs `with_limits`; run_tools.rs summary | plan-card, plan-change, plan-net (live only) |
| What each message carries (brain-chats.js recall): the chat's summary, the topic notes that fit, and with Relevant memories only on, the memory lines that fit (by project bank; only [always] lines stay in the instructions); remember tags a fact with its project. Matching is by words only: Bob matches by meaning when its embedding model is running, which isn't ported (unproven in our lab against the meaning path) | `brain/src/agent/recall.rs`; live.rs (fills Env.recalled; `mem_project`); prompt.rs `memory`; run_tools.rs `remember` | memory-recall (live only); hk-run still matches with its topics file |
| Job time limit (Jobs helpers, timeLimit): the job clock event, the card asking for more time when the minutes are used (no answer in 2 minutes is a no; time on cards doesn't count), the wrap-up note. Stop after this step: POST /api/stop-after for the window's button (the loop side was already ported) | live.rs `time_check`, `answered`, `stop_after_step`, `post_stop_after`; flow.rs top of each step; job_helps.rs `time_minutes`, `time_ask`; lib.rs route | job-time-limit (the clock events; the time-up card can't be reached in a recording, as Bob runs on the real clock) |
| Jobs helpers that steer the work: Run tests after code edits (the project's test command found from the edited file, at most 8 folders up; one go back to run it before saying done), One question before a vague big job (a hint to ask once), Remember a "no" (a hidden line in the chat with the reason typed on the card), Reuse look-ups (the same search or page within the hour is the kept answer, no new step). Also the pasted-text note (a long paste is answered from the message). Steer and Job receipt still refuse by name when on | job_helps.rs `test_command_for`, `big_ask`, `no_note`, `LookCache`; flow.rs (code edits, tests nudge, noes, ask-first and pasted notes); live.rs `deny_note`, `tool_now` (the cache) | ask-first, pasted-text, run-tests, remember-no, lookup-cache (run-tests and remember-no are live only) |
| Job receipt (Jobs helpers, receipt): the files changed, commands run and pages read, as a receipt event under the answer and kept on the saved answer; Undo for a file (POST /api/jobs/undo) only while it still holds what was written, a created file goes to backups/undone; undo records last a week. "~/" paths get their Undo too (Bob left them without). The chat page draws the receipt (Open, Undo), the time bar, Stop after this step and file:line links (pages/chat; the Deny reason box was already there). Not yet checked in the app; file:line links open through the system's handler for vscode:// and file:// addresses, unproven on each system | job_helps.rs `receipt_before`, `receipt_after`, `undo_receipt`, `prune_receipts`; live.rs `tool_now`, `answered`, `post_jobs_undo`, Desk::new; lib.rs route; flow.rs (reply.receipt) | job-receipt |
| Steer mid-job (Jobs helpers, steer): a message typed in the chat of the job running now goes to that job as a note (at most 3 waiting, 400 characters each) with a line in the chat at once; the job reads the notes at the start of its next step, once more if they came while it answered, and the chat says so; notes it never read are named when it ends. Lines have no emoji (Bob's had one). With this, no Jobs helper refuses | live.rs `steer`, `take_notes`, `notes_waiting`, run_job; flow.rs (each step, after the answer); job_helps.rs `steer_line`, `note_for_big`, `note_after_answer`, `note_got_line`, `note_missed_line` | none recorded: a message sent while a job runs can't be scripted in record.mjs; unit tests in live.rs and job_helps.rs |
| Brains other than Qwen (tool-sets.js): GPT-OSS gets its own list_folder and search_files wording, leaves out mcp_tools and keeps an added tool group one message; Gemma 4 and brains of no known family get Bob's own wording. Before, every non-Qwen brain was refused. Lightsmith difference: sessions and the specialist hats aren't ported, so every family leaves out pick_session and ask_specialist (and their prompt lines) for now; house.rs `value_as_lightsmith` takes them out of Node's recordings so the rest is compared byte for byte. Next: port the hats, then sessions, and drop that difference | tools.rs `tool_set`, `tool_schemas_in`; flow.rs `Sticky::keep` (turns); house.rs; tests/prompts.rs (Qwen 4 rerun only for Qwen recordings) | family-gpt-oss, family-gemma, family-unknown |
| The Add it card: a path outside the ticked folders (Files Hand, write_file's "I can only save in:") puts a card under the chat that adds the folder to Hands, and the job carries on after the press (POST /api/setup/answer) | `files_hand.rs` `refused_folder`, `folder_refused`; live.rs `offer_folder`, `post_setup_answer` | files-folder-offer |

Bob PR 489's output cap and Visual Studio folders came with the Run Hand (see [bob-489-port.md](bob-489-port.md)).

Differences from Bob in the Files Hand: an entry over 64 bytes is deflated with miniz_oxide, not zlib, so a zip can
differ in size by a few bytes while holding the same files; the print action is refused by name (no printer call yet);
Sort and rename's folder pruning is not ported (that Hand is still refused).

Still refused around these Hands: any other Hand switched on, "Allow this here for today",
Strict offline commands and No internet (commands kept off the internet), and run_command, file_hands, undo_files,
convert_file, office_make or office_edit inside ask_together.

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
| Browser, Apps, MCP, Schedules, Maker, Routines, Tool packs Hands | hands-*.js | the rest of Bob's Hands |
| Apps, MCP, Schedules, Security, Maker, Routines, Tool packs Hands | hands-*.js | the rest of Bob's Hands |
| email, calendar, pictures, music, video tools | tools.js, painter | everyday tools |
| Pictures sent to the brain (an attached picture) | llamacpp.js image_url parts, the picture reader (mmproj) | the engine launcher (brain/src/engine/) doesn't load a picture reader yet, so this needs launcher work first |
| Specialist hats (ask_specialist) and sessions (pick_session) | brain-hats.js, auto-session.js | Bob hides both on Qwen and GPT-OSS, so they only matter for other brain families |

## Not yet checked in the app

None of this has run on a real model in the app yet. The first real check is the Rust brain chat check on npc
(runner thread), then a run_command job there.

## Code map locations

- [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md): hands_run.rs, files_hand.rs, office_hand.rs, mcp_hand.rs, apps_hand.rs, live.rs, prompt.rs, flow.rs.
- [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md): hands_run.rs, files_hand.rs, office_hand.rs, mcp_hand.rs, browser_hand.rs, browser_cdp.rs, live.rs, prompt.rs, flow.rs.
- [brain/src/MAP.md](../../brain/src/MAP.md): zip.rs, recycle.rs.
- [brain/tests/prompts/cases.json](../../brain/tests/prompts/cases.json) and `brain/tests/golden/prompts/`.
