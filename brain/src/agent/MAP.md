# The chat turn: Node map and Rust port

This covers what Bob's Node brain (app/src) sends to its model server during one chat turn, and where each part now lives in Rust. Step 3 of PORT.md.

## Who builds what (Node)

| Part of the request | Node | Rust |
|---|---|---|
| The turn: queue, job, Effort, moot or solo | brain-turns.js `startTurn` and `run` | flow.rs `replay` |
| One run of the job loop (steps, tools, notes) | brain-run-on.js `runOn` | flow.rs `run_on` |
| System prompt (identity, look, front desk, "time in the note") | persona.js `systemPrompt`; brain-prompting.js `backstory`, `about`; brain-chats.js `memory` | prompt.rs `system_prompt` |
| Limits and what Bob can do (Hands, toolbox line, web, offer_setup, "not set up") | brain-prompting.js `withLimits`; brain-words.js `realPcPrompt`; web.js `webPrompt`; hands.js `handsPrompt` | prompt.rs `with_limits` |
| Turn note (time, Right now, Effort line), placed just before the latest user message | brain-run-on.js `turnNote`; brain-words.js `realState`, `meanwhileNear`; moot.js `effortPrompt`; solo-effort.js `soloPrompt` | prompt.rs `turn_note`, `real_state`; flow.rs `meanwhile_near` |
| Hidden notes before the first step | stale-asks.js `settleOld`; loop-help.js `PASTED_NOTE`; job-steps.js `planLine`; the part's own note (`job.soloStep`) | prompt.rs `settle_old`; flow.rs (the others refused) |
| Per-step tail note | loop-help.js `onTrackNote`, `LAST_ROUND_NOTE` | prompt.rs `on_track_note`; words.rs |
| Tool list | brain-prompting.js `frontDeskTools`, `toolSchemas`; toolbox.js `groupsFor`, `guessGroups`, `fillUseTools`, `tidySchema`; tool-sets.js; tools.js (schemas) | tools.rs; tools.json |
| Thinking per step | step-thinking.js `stepThink`; solo-effort.js `soloThink` | flow.rs `step_think` |
| Which brain, and its memory size | moot.js `draftBrain`, `reviewBrain`; brain-lanes.js `modelFor`; solo-effort.js `soloBrain` | flow.rs `run_on`, `reviewer` |
| Body: messages shape, tools, stream, max_tokens, sampling, thinking switch | llamacpp.js `post`, `toOpenAI`; model-family.js `familyOf`, `samplingFor`, `thinkKwargs` | request.rs |
| Second look (High, Extreme) | moot.js `runMoot`, `checkTask`; brain-hats.js `runHat`, `wearHat`, `handoff`; clan.js `copyName` | flow.rs `moot`, `reviewer`; hats.rs |
| Effort on one brain (High, Max) | solo-effort.js `soloRun`, `reviewTask`, `planGateTask`, `stepNote`, `planSteps`, `weakAnswer`, `soloLedger` | flow.rs `solo_high`, `solo_max`; hats.rs |
| Facts first | facts-first.js (needs Web search) | refused with Web search |
| Engine side (Conductor, thinking budget, priming) | conductor.js, llamacpp.js | not part of the body: they change when a reply is stopped and which engine runs, not what is sent. Priming requests (stream false, max_tokens 1) are left out of the recordings. |

Bob's fixed words come from his source through tests/prompts/gen-words.mjs (words.rs, generated; do not edit by hand). The tool schemas in tools.json were taken from his requests and checked against his source.

## The steps of a turn, by Effort

Effort means more workflow steps, never more thinking. Thinking is on for planning and reviewing (step 0 before any tool ran, the reviews, Max's plan); a step after a tool result does not think. There are no thinking budgets in the body.

**Low.** One run of the loop on the chat brain, thinking off (`enable_thinking: false`), loaded with 32768 tokens of chat memory, so `max_tokens: 32768`. Each tool call adds a step: the same system prompt and tool list, the turn note in the same place, the call and its result at the end.

**Medium.** One run on the big brain (draftBrain, `think: 'medium'`, no memory size given, so no `max_tokens`). Step 0 thinks (Qwen's thinking preset, temperature capped at 0.6 with tools). After a tool ran, the steps turn thinking off. The turn note carries the Medium line.

**High.** The Medium draft with `think: 'high'` and the High line, then the moot: if the draft is 200 characters or more (or used tools), the reviewer copy (on the Review slot, or the main brain when that slot is empty) gets its own system prompt (the hat's, with the time read when it starts), a user message with the handoff packet plus the check task, and its three read-only tools. A fix round by the workbench copy only follows when code changed this turn.

**Max (Extreme).** As High with the Extreme line. A second fix and check only when code changed.

**With "Effort on one brain" on (soloEffort, off by default):**

- Medium: one run with the solo Medium line; thinking on step 0 only.
- High: the job, then his own review (main brain, `think: 'medium'`, read-only tools, the review task with the record of what he did), an improve round if it didn't say "Looks right.", and one more go if the answer holds no result.
- Max: the plan (PLAN_NOTE as a hidden note at the tail, only the look-only tools), the plan check (no tools, one step, so LAST_ROUND_NOTE at the tail and temperature 1), one run per plan step (each step note at the tail), the answer (ANSWER_NOTE, no tools), his review (BETTER), up to two improve rounds. Every request thinks (`soloThink` returns 'high' for Max).

The system prompt and the tool list are worked out once per run and stay the same at every step; the turn note sits before the latest user message; everything per step goes at the tail. tests/prompts.rs checks this on every recorded case (the two-turn and clock cases show the prefix staying the same into the next turn).

## How the recordings are made

tests/prompts/record.mjs starts Bob's real brain the way tests/parity.rs does (BOB_TEST=1, a temp home, TZ=UTC, a dead Ollama address) with his own engine pointed at tests/prompts/mock-model.mjs, a stand-in llama-server that answers with each case's scripted replies (tool calls included) and logs every request body. Cases are in tests/prompts/cases.json; recordings in tests/golden/prompts/.

Bob's own tests do not freeze the clock, so the recorder does: tests/prompts/fake-pc.mjs is loaded with `node --import` and makes `new Date()` (no arguments) read a time from a file (Date.now stays real, so timers work). It also fixes the memory figures (32 GiB, 20 free). The mock moves the clock by `clockStepMs` per request, which the clock case uses to show the turn note keeps the time read at the start of the turn (9:26 for both steps of turn 1, 9:40 for turn 2). Only the temp folder is written as `<HOME>` in the files; no time text is rewritten.

## Refused rather than guessed

The builder returns `Unsupported` naming the setting or situation instead of sending something Node wouldn't. On a default home every case runs; refused today:

- settings: everything listed in `mod.rs check_settings` (Web search, Hands, sessions other than Normal, tool learning, personality dials, presets, plan before big jobs, cloud helpers, rented and borrowed brains, more-tools switches, sampling set by hand, and so on), a brain in a slot other than the main one, Think to plan and review switched off, a time zone other than UTC;
- messages whose words add a tool group (only the core tools' schemas are ported), a long pasted text, an ask with two or more things to do, a turn with the cat moment (turns 7, 27, 47...), pictures, a chat long enough for old results to be tidied, older Hand tool results;
- loop paths: the last step of a capped run, tool calls in a no-tools step, a review that calls tools, the workbench fix round, a Max job with no plan or out of budget, an answer that holds no result (ANSWER_AGAIN), brain families other than Qwen (their tool wording).

## Node behaviour worth knowing

- Max with Effort on one brain thinks on every request (`soloThink` returns 'high' for every phase). That doesn't fit "thinking only on plan and review"; ported as Node does it, for the owner to decide.
- The moot's check task leaves `{{USER}}` unreplaced in what the reviewer reads (moot.js CHECK_TASK). Ported as is.
- The reviewer's system prompt carries the live time (`this.now()`), not the "given in the note" wording, so a review's prefix changes every minute.
- Hidden notes (Max's plan and step notes, carry-on notes) and the moot's check and minutes stay in the saved chat and are sent again in later turns.
- `max_tokens` depends on how the engine loaded the brain: a brain loaded with a size sends it, one loaded with none sends nothing. A Low turn after a Medium one on the same brain may differ; unproven in our lab, as we have yet to test.
- The time text is ICU's: newer ICU versions write a narrow no-break space before "a.m."; the recordings show plain spaces.
- With housekeeping on (the default), the Memory model can add tool groups by meaning; that comes in through `Env.meaning_groups`.
- Max's plan retry removes the tries from the chat when no plan comes (`msgs.splice`), so that path changes the prefix mid-job.
- The handoff packet always holds five blank sections' worth of newlines before "Session:", even when the sections are empty.

## What is left for the loop, and a plan

1. **Tools.** Port each tool's schema with its group (tools.json grows; gen-words.mjs can write them from Bob's source), then the tools themselves, group by group, each behind its own parity cases (record.mjs takes a case per tool). Tool results then come from Rust, not the script.
2. **Loop guards and nudges.** Mend and bounce calls (loop-help.js), repeat guard, said-but-not-done and "I can't" retries, the steps check (job-steps.js), facts first, the last step and extra steps. Each adds a hidden note and a step; record a case that triggers each one.
3. **Approvals and cards.** ask_together, offer_setup, plan cards, time limits: a card waits for the person, so the loop needs a pause point and a way to carry on (job.carryOn).
4. **Queue and jobs.** The per-session lanes, queue file, pause, park, requeue and session switches (brain-turns.js), and the handoff record (handoff.js Ledger).
5. **Events stream.** token, tool, announce, steps, done and the rest on /api/events, in Node's order, so the window can't tell the two apart (record the event stream next to the requests).
6. **Engine calls.** POST to Lamplight with a connect timeout only, check /health before calling it lost, stream the reply, and keep the body exactly as request.rs builds it.
7. **The rest of the turn.** Mid-job messages, borrowing and rented brains, old results tidied in long chats, the cat moment, recalled memories and topics, pictures, sessions and presets: each one lifts an `Unsupported` row once it has a recorded case.
