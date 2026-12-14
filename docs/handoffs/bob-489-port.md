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

## Still to port

| PR 489 item | Rust place | State |
|---|---|---|
| Stable prompt prefix, `cache_prompt`, `id_slot` | request.rs body | not started |
| Autonomy: a timed-out card never blacklists a tool; non-destructive work runs without asking | live.rs approvals | not started |
| run_command output cap (first 5,000 + last 20,000 characters) | hands_run.rs `cap_output` | done with the Run Hand port ([rust-brain-tools.md](rust-brain-tools.md)) |
| Loop key over the whole command and arguments | guards.rs `call_key` | not started |
| read_file 800 lines / 32,000 characters, case-insensitive find, dedup of same reads | file_tools.rs | not started |
| Job time limit setting | flow.rs guards | not started |
| extraWriteRoots, scoped .py allowlist | file_tools.rs | not started |
| Specialist hats with file tools, threads in parallel, a hat pinned per thread | hats.rs, chats | not started |
| Windows VS 2022 CMake and MSBuild on PATH | hands_run.rs `vs_paths`, `safe_env` | done with the Run Hand port; not yet checked on a Windows machine with Visual Studio |
| Bob's unhobbling audit (handoffs issue 38): no 6-tool cap for frontier models, no per-step re-asks, give the goal not a fixed procedure | tools.rs, flow.rs | not started |

## Code map locations

- [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md): text_calls.rs, live.rs, flow.rs.
