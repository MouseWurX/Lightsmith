# Handoff: Bob PR 489's harness fixes in the Rust brain

Bob PR 489 (merged in Bob, Dec 2026) fixed what hobbled Bob's long coding runs. The owner wants all of it in
Lightsmith ("everything that hobbled the runs has to stop"). This file tracks the port, one part per pull request.

## Part 1: calls written as text (this PR)

- `brain/src/agent/text_calls.rs`: textCalls, looksLikeTextCall and cleanHarmony as PR 489 hardened them: Qwen's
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
| Autonomy: a timed-out card never blacklists a tool; non-destructive work runs without asking (f5aba50) | live.rs approvals | nothing to port yet: with Work without asking on, the Rust brain shows no card at all, and a card nobody answers is still refused by name (the job-waits-for-OK path isn't ported); the "said no" memory it also touched isn't ported |
| run_command output cap (first 5,000 + last 20,000 characters) | hands_run.rs `cap_output` | done with the Run Hand port ([rust-brain-tools.md](rust-brain-tools.md)) |
| Loop key over the whole command and arguments (d65a5d3) | guards.rs `call_key`, `norm_args` | done, with Bob's test cases as a unit test |
| read_file: the same slice read twice in a turn answers a short note (8dc5e29). PR 489 keeps the 20,000-character limit; the 800 lines / 32,000 characters noted here before were not in it | run_tools.rs `read_file` | not started |
| Job time limit setting | flow.rs guards | not started |
| extraWriteRoots, scoped .py allowlist | file_tools.rs | not started |
| Specialist hats with file tools, threads in parallel, a hat pinned per thread | hats.rs, chats | not started |
| Windows VS 2022 CMake and MSBuild on PATH | hands_run.rs `vs_paths`, `safe_env` | done with the Run Hand port; not yet checked on a Windows machine with Visual Studio |
| Bob's unhobbling audit (handoffs issue 38): no 6-tool cap for frontier models, no per-step re-asks, give the goal not a fixed procedure | tools.rs, flow.rs | not started |

## Code map locations

- [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md): text_calls.rs, live.rs, flow.rs.
