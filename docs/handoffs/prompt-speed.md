# Handoff: prompt speed (the steady prompt)

Thread "Speed up the prompt path to the engine", Dec 8, 2026. The owner wants the fastest prompt path from the
Rust brain to Lamplight: the models we run first (Qwen 4 35B-A3B, uncensored IQ4_XS on npc), then any family.

Code map: [brain/src/MAP.md](../../brain/src/MAP.md) "Prompt speed", [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md)
"The steady prompt", [tools/prompt-check/MAP.md](../../tools/prompt-check/MAP.md).

## What was slow (read from the code and Qwen 4's template, Dec 8)

The engine reuses its cache up to the first token where a request differs from the last one, and reads the rest.
A hybrid brain (Qwen 4: Gated DeltaNet and sparse attention, 3 to 1) can only go back to a saved checkpoint, so a
change early in the prompt means reading the whole chat again. Causes found, biggest first:

1. **Qwen 4's effort line is the first line of the prompt.** Qwen's template writes "Reasoning effort is set to X."
   at the top. Planning steps think and doing steps don't, so every switch re-read the whole chat (twice per Medium
   turn at least).
2. **"medium" is not a Qwen 4 effort.** Its template takes off, low, high, xhigh and raises an error on anything else.
   Lightsmith sent "medium" for Medium and High, and only at the top of the body; upstream llama-server reads the
   effort from `chat_template_kwargs`. So a Medium step either failed or thought at high.
3. **Reasoning was dropped.** Qwen 4's template keeps past reasoning (preserve_thinking, on by default; Lamplight
   next50 logs it), but Lightsmith never sent `reasoning_content` back, so the prompt no longer matched what the
   engine held from the moment the model had thought.
4. **Notes that move.** The turn note (time, Right now, Effort line) sat before the newest message and was thrown away
   the next turn; the "where we are" note after the second tool step was thrown away every step.

Still there, not changed here: a step with no tools (the last round, a soft stop, Max's plan check) sends no tool
list, and every Qwen template writes tools at the top; a new memory or a tool group added mid-chat changes the system
prompt; the reviewer's system prompt carries the live time; Qwen 3.5 and 3.6's own template refuses a system message
that isn't first (Lightsmith's mid-chat notes), so those families need Bob's template (`template_for`).

## What changed (all behind `steadyPrompt`, Settings > Models > Keep prompt cache, off by default; except 2)

- Qwen 4's effort: `off` for doing steps, `low` for every thinking step, sent at the top and in
  `chat_template_kwargs` with `enable_thinking`. Always on: the old value was a bug. Cloud Qwen 4 Max follows (low).
- The turn note is written once after the message and saved with the chat; the per-step note and a switch offered
  mid-turn go at the end and stay.
- Each reply's reasoning is kept with it and sent back.
- On Qwen 4, the launcher passes Lightsmith's own template (`brain/src/engine/qwen4-steady.jinja`, written to
  `<dataDir>/templates/`): Qwen's, with the effort line fixed at low. Doing steps still close thinking at the end, so
  they don't think. A template set by hand for the brain wins.

## Numbers so far (no engine, no GPU)

`tests/live.rs steady_prompt_only_adds_to_the_last_request`: a three-turn chat (Medium with three tool steps, Low,
Medium with one), 7 requests, characters the engine reads again after the first request:

| Brain | Bob's way | Steady prompt |
|---|---|---|
| Qwen 4 (message level, effort line counted) | 29,981 of 55,507 | 1,874 of 60,374 |
| Qwen 3.6 | 3,112 of 55,495 | 1,870 of 60,352 |
| Qwen 3 | 3,106 of 55,477 | 1,864 of 60,319 |

Rendered through Qwen 4's real template with `render_check.py`: Bob's way 47,469 of 90,454 characters read again
(three requests re-read the whole prompt); steady prompt with our template 2,710 of 95,110, every request only adds.
The steady chat is about 5% longer, because notes and reasoning stay. Unproven in our lab, as we have yet to test, in
seconds on a real card.

## Next

1. **npc run (needs the owner's go; the queue was paused by him on Dec 7).** Build `prompt-bench` for Windows and run
   it as a queue job: `prompt-bench --exe <Lamplight next50 llama-server.exe> --gguf <Qwen4-35B-A3B-Uncensored-IQ4_XS.gguf>
   --out result.json --runs 2` (card job, about 12 GB RAM, about 30 minutes). Compare prompt seconds, tokens reused,
   first-word time, and the three answers side by side for quality. The installed engine (b12359) can't load Qwen 4;
   the bench takes the engine path on its command line.
2. If the numbers hold and the answers are as good: turn `steadyPrompt` on by default (decisions.md entry), and a
   person checks it in the app.
3. Lamplight asks: A14 in [between-projects.md](between-projects.md).
4. Then other families: Qwen 3.5/3.6 (hybrid too) need a template that takes mid-chat notes and keeps reasoning;
   Gemma 4 and gpt-oss chat is not ported yet (tool wording).
