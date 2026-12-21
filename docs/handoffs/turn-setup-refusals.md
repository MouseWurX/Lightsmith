# Handoff: turn setup refusals (slice 3 of the Rust-brain-only plan)

Every refusal at the start of a chat turn stopped the whole turn in the real app. This work lifts the ones in slice 3
of the plan (the project's rust-only slice list): `flow.rs` around `check_env`, `run_on` and `run_steps`, the
`check_settings` rows in `agent/mod.rs`, and `engine/args.rs`.

## Code map places

- `brain/src/agent/flow.rs`: `fit_ctx`, `step_thinking_on`, `check_env`, `low_ctx_for`, `mend`, `not_offered`,
  `RETRY_THINKS_LINE`, `run_on` (a later part of a job), `run_steps` (retry thinking, the plain loop's messages, the
  on-track note), `mend_calls`, `tool_round` (near key, hints, looks side by side), the hat loop's notes.
- `brain/src/agent/loop_help.rs` (new): `off`, `plain`, `checks_on`, `on`.
- `brain/src/agent/live.rs`: outside text not marked with the plain loop; the wake loads a long coder at its long size.
- `brain/src/agent/mod.rs` `check_settings`: the loop helper rows are gone.
- Maps: [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md) (Loop guards and nudges, loop helpers row).

## Done (recorded against Bob 4ac3ae6, byte for byte in tests/prompts.rs and tests/live.rs)

| Refusal | Now | Case |
|---|---|---|
| A brain file that says its own context length (fitCtx) | The size asked is capped at the file's length (`fit_ctx`). The live desk doesn't read it yet (`Env::max_ctx` is None there), so nothing changes in the app; the engine launcher loads at what it can | unit test |
| A brain in another slot (Painter, Quick, Voice, Memory, Video, Music...) | Runs. No chat request reads those slots; their tools do | other-slots |
| Think to plan and review switched off | Every step keeps the turn's thinking (step-thinking.js) | step-thinking-off |
| A later part of a job whose ask is no longer the last message | Starts as a first run (the ask goes in again), as Node does | unit test of the path only |
| A retry on a long coder brain | Thinks it through from there on, with "Trying again, thinking it through this time." Its Low step and the wake also load its long memory (262,144; 131,072 for "-q3"), which Lightsmith missed before | coder-retry |
| A call to a tool this job can't be offered | Goes back unrun with NOT_OFFERED's line | not-offered |
| Loop helpers switched off ("Better tool calling" off, loopHelpOff) | Ported: each helper by name, and the plain loop (one system prompt with the time and the turn's lines, no turn note, no on-track or last-round note, outside text unmarked, no answer checks) | tool-help-off, loop-help-some-off |
| Loop helpers on for tests (loopHelpOn) | "think": every retry thinks it through | loop-think |

## Not done yet (next steps)

1. Built-in graphics (`sharedGraphics`, the Legion Go): Node's apu-fit.js (place the brain wholly on the graphics,
   split, or on the processor; step down after running out of memory, kept in engine-care.json; the chat memory
   shortened so Windows keeps its share), and its touches in buildArgs (no expert copy cache, the Conductor's capped
   step, the RAM cache size). `engine/args.rs build_args` still refuses it, and `check_settings` too. Port with a
   case in tests/engine/cases.json recorded against Bob (tests/engine_args.rs).
2. Qwen presets set by hand (`qwenPresets.on`): samplingFor's `own`. Needs the config in `request::Ask`, which PR 140
   adds as `lc`; port after PR 140 merges, then lift the row.
3. The live desk could fill `Env::max_ctx` from the brain file (engine/gguf.rs) so `fit_ctx` acts in the app.

## What failed

Nothing failed. Not yet checked in the app.
