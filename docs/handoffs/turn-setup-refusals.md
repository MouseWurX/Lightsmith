# Handoff: turn setup refusals (slice 3 of the Rust-brain-only plan)

Every refusal at the start of a chat turn stopped the whole turn in the real app. This work lifts the ones in slice 3
of the plan (the project's rust-only slice list): `flow.rs` around `check_env`, `run_on` and `run_steps`, the
`check_settings` rows in `agent/mod.rs`, and `engine/args.rs`.

## Code map places

- `crates/brain/src/agent/flow.rs`: `fit_ctx`, `step_thinking_on`, `check_env`, `low_ctx_for`, `mend`, `not_offered`,
  `RETRY_THINKS_LINE`, `run_on` (a later part of a job), `run_steps` (retry thinking, the plain loop's messages, the
  on-track note), `mend_calls`, `tool_round` (near key, hints, looks side by side), the hat loop's notes.
- `crates/brain/src/agent/loop_help.rs` (new): `off`, `plain`, `checks_on`, `on`.
- `crates/brain/src/agent/live.rs`: outside text not marked with the plain loop; the wake loads a long coder at its long size.
- `crates/brain/src/agent/mod.rs` `check_settings`: the loop helper and built-in graphics rows are gone.
- `crates/brain/src/engine/apu_fit.rs` (new), `engine/args.rs` (`apu_place`, `apu_need`, `hand_placed`, the Conductor on built-in graphics, the RAM cache), `engine/server.rs` (`start` steps down and loads again, `apu_step_down`, the crash watch).
- Maps: [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md) (Loop guards and nudges, loop helpers row), [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md) (engine rows).

## Done (recorded against Bob 4ac3ae6, byte for byte in tests/prompts.rs and tests/live.rs)

| Refusal | Now | Case |
|---|---|---|
| A brain file that says its own context length (fitCtx) | The size asked is capped at the file's length (`fit_ctx`). The live desk doesn't read it yet (`Env::max_ctx` is None there), so nothing changes in the app; the engine launcher loads at what it can | unit test |
| A brain in another slot (Painter, Quick, Voice, Memory, Video, Music...) | Runs. No chat request reads those slots; their tools do | other-slots |
| Think to plan and review switched off | Every step keeps the turn's thinking (step-thinking.js) | step-thinking-off |
| A later part of a job whose ask is no longer the last message | Starts as a first run (the ask goes in again), as Node does | unit test of the path only |
| A retry on a long coder brain | Thinks it through from there on, with "Trying again, thinking it through this time." Its Low step and the wake also load its long memory (262,144; 131,072 for "-q3"), which Lightsmith missed before | coder-retry |
| A call to a tool this job can't be offered | Goes back unrun with NOT_OFFERED's line | not-offered |
| Loop helpers switched off ("Better tool calling" off, loopHelpOff) | Ported: each helper by name, and the plain loop (no on-track, last-round or waiting-switch note, outside text unmarked, no answer checks). Done differently on purpose: Bob puts the turn time in the system prompt with the helpers off, which changes the prefix every turn; Lightsmith keeps its steady system prompt and the turn note near the end (stable prefix, tests/prompts.rs and tests/live.rs `plain_prefix`) | tool-help-off, loop-help-some-off |
| Loop helpers on for tests (loopHelpOn) | "think": every retry thinks it through | loop-think |
| Built-in graphics (`sharedGraphics`, the Legion Go), in the chat and in the engine launcher | Bob's apu-fit.js (`engine/apu_fit.rs`, `args.rs apu_place`): wholly on the graphics when the file, chat memory, working buffers and driver fit the memory free now less "Memory kept for Windows"; else as many layers as fit (at least a quarter); else the processor alone (`--device none`, kept memory-mapped). After running out of memory while loading (twice at most) or in a crash: half the graphics, then the processor, then half the chat memory, kept per brain in `engine-care.json` `apuFit` (Bob's own file and key) with a line in the chat. The Conductor reads at most step 2048 there, no fill, no step picked by speed; the RAM cache keeps Windows' share. Not ported: the chat memory shortened before a load so Windows keeps its share (brain-lanes.js apuRoom, memCut) and leaving the picture reader out for room (shutEyes); a load that still doesn't fit steps down after failing instead | tests/engine/cases.json "built-in graphics: ..." (5 cases, recorded against Bob); apu_fit.rs unit tests |

| Qwen presets set by hand ("Qwen word settings", `qwenPresets.on`) | Each Qwen3.6 request takes the preset picked by hand for its kind (quick with no thinking, coding on the coding copy, thinking otherwise) over Qwen's own, below the config file's llamacpp.sampling; a temperature picked by hand isn't cooled for tools (request.rs `sampling_with`, `Ask::presets`) | qwen-presets |

## Not done yet (next steps)

1. The live desk could fill `Env::max_ctx` from the brain file (engine/gguf.rs) so `fit_ctx` acts in the app.

## What failed

Nothing failed. Not yet checked in the app. Built-in graphics needs a real check on the Legion Go (unproven in our lab, as we have yet to test it there).
