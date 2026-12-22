# Handoff: Bob PR 489's harness fixes in the Rust brain

Bob PR 489 (merged in Bob, Dec 2026) fixed what hobbled Bob's long coding runs. The owner wants all of it in
Lightsmith ("everything that hobbled the runs has to stop"). This file tracks the port, one part per pull request.

## Part 1: calls written as text (this PR)

- `crates/brain/src/agent/text_calls.rs`: textCalls, looksLikeTextCall and cleanHarmony as PR 489 hardened them: Qwen's
  XML form with any spacing, entity-escaped and multi-line values; gpt-oss Harmony; JSON calls anywhere in the reply.
- live.rs: a reply with no real calls is read for calls written as text, which then run as real calls (ids
  `call_text_N`). Before, the Rust brain stopped the turn with "not ported yet" whenever a reply started like a call.
- flow.rs: a reply that still holds an unexecuted XML call is asked again with a hidden note, twice at most.

Tested: unit tests in text_calls.rs; the brain's parity tests (prompts, live, checks) still match Node. Not yet
checked in the app with a real model.

## Reading PR 489

Bob is public: `git fetch --depth=60 https://github.com/MouseWurX/Bob refs/pull/489/head:pr489` (read only). Its own
commits: 2815577, 98c9e50, fd24096, 7b33b82, f93a8ef, 0cdc3c3, d65a5d3, dbc34c6, f5aba50, 8dc5e29, 4de3630, 0abf991,
c0f9f42, and 31c6afc after the merge with Bob's main.

## Still to port

| PR 489 item | Rust place | State |
|---|---|---|
| Stable prompt prefix, `cache_prompt`, `id_slot` (f93a8ef) | request.rs `body`, `one_slot` | done: every engine request asks the engine to keep the prompt (`cache_prompt`) and, while it runs one slot (llamacpp.parallel 1, the default), uses slot 0. The tools were already written the same way each time. The parity tests read Bob's older recordings with these two keys added (house.rs `value_as_lightsmith`) |
| Autonomy: a timed-out card never blacklists a tool; non-destructive work runs without asking (f5aba50) | live.rs approvals, `free_on` | done another way: with Skip approvals on, the Rust brain shows no card at all (only money and data out keep one), so nothing can time out; with it off, a card nobody answers says "not done, nobody answered" and blacklists nothing |
| run_command output cap (first 5,000 + last 20,000 characters) | hands_run.rs `cap_output` | done with the Run Hand port ([rust-brain-tools.md](rust-brain-tools.md)) |
| Loop key over the whole command and arguments (d65a5d3) | guards.rs `call_key`, `norm_args` | done, with Bob's test cases as a unit test |
| read_file: the same slice read twice answers a short note (8dc5e29). PR 489 keeps the 20,000-character limit; the 800 lines / 32,000 characters noted here before were not in it | live.rs `read_key`, `READ_AGAIN`, `Live.reads` | done, keyed on the file, line, part and find with the file's change time (Bob's key left part and find out, so the next part of a file got the note; and his note named lines from the file's size). No recorded case: Bob's recordings are older than it |
| Job time limit setting (fd24096) | config.rs `job_timeout_minutes`; agent/job_helps.rs `time_minutes` | ported: defaultJobTimeoutMinutes (1 to 480) sets the job time limit's minutes. In Bob PR 489 it only reaches the always-on ceiling, which is off, so there it changes nothing; here it does what its name says |
| extraWriteRoots, scoped .py allowlist (98c9e50, 31c6afc) | config.rs `clean_extra_write_roots`; run_tools.rs `extra_write_roots`, `readable_roots`; file_tools.rs `may_change`, `write_roots`, `py_ok`; files_hand.rs `guard` | done: settings.json "extraWriteRoots" folders are read and written like the read folders and work with the Files Hand; a .py may be written inside them; the checks run read-only first. Deliberate difference: Bob's own code folder and work folders are not opened (Lightsmith never writes its own program). Autonomy's write-anywhere rule (outsideOk) is ported on its own row below |
| edit_file: the find text found across Windows line breaks and spaces at line ends, and a miss says where its first line is (Bob's Dec 6 looseFind and missHint, in PR 489's tree) | file_tools.rs `loose_find`, `miss_hint`, `apply_edits` | done; tests/live.rs `NEWER_BOB` reads the edit-file recording with the newer words |
| Specialist hats with file tools, threads in parallel, a hat pinned per thread (4de3630, 0abf991, c0f9f42) | hats.rs, chats | nothing to port: in PR 489 these commits add only comments and a test of the hats table's shape, no working code. The tinker hat's workflow rules (7b33b82, prompt text) go in when ask_specialist and the tinker hat are ported |
| Windows VS 2022 CMake and MSBuild on PATH | hands_run.rs `vs_paths`, `safe_env` | done with the Run Hand port; not yet checked on a Windows machine with Visual Studio |
| Bob's unhobbling audit (handoffs issue 38): no 6-tool cap, no per-step re-asks for frontier heads, give the goal not a fixed procedure | guards.rs `MAX_CALLS_PER_REPLY`, flow.rs `tool_round` | Dec 21: the 6-call cap is lifted for every brain (ceiling 64 against a broken model; `every_call_in_a_reply_runs`; Bob's seven-calls recording is on the tests' `NOT_BOB` list). Per-step notes are tail notes (no extra round, cache-safe) and the promise/claim re-asks push a job on, so they stay for the local model. Heads-only changes wait for the chat heads port |
| Skip approvals saves outside the ticked folders (Bob's Dec 6 outsideOk and outsideWrite, in Bob main) | file_tools.rs `outside_ok`; job_helps.rs `outside_write`; live.rs `answered` | Dec 21: done. The save goes ahead and is always on the receipt with its Undo (`outside: true`), receipt switch on or not. Lightsmith's own program, data folder and settings files stay closed. Test: tests/live.rs `with_skip_approvals_on_a_save_outside_the_ticked_folders_goes_ahead_on_the_receipt` |

## Code map locations

- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): text_calls.rs, live.rs, flow.rs.


The "do not port these limits" list for every port is [docs/no-hobbles.md](../no-hobbles.md).
