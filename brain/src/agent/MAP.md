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
- Max: the plan (PLAN_NOTE as a hidden note at the tail, only the look-only tools), the plan check (no tools, one step, so LAST_ROUND_NOTE at the tail and temperature 1), one run per plan step (each step note at the tail), the answer (ANSWER_NOTE, no tools), his review (BETTER), up to two improve rounds. In Node every request thinks (`soloThink` returns 'high' for Max); Lightsmith thinks only on the plan and the reviews (see below).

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

- **A Bob bug fixed in Lightsmith (deliberate difference).** Max with Effort on one brain thinks on every request in Node (`soloThink` returns 'high' for every phase). The owner's rule (Dec 1) is thinking on plan and review steps only, off for tool steps, drafts and the answer, at every Effort including Max. flow.rs `step_think` follows the rule: Max's plan thinks, its steps and answer don't. tests/prompts.rs (`deliberate`) checks those requests equal Node's in everything but the thinking switch and the sampling preset it picks, and that they say `enable_thinking: false` (3 requests in the solo-max recording).
- The moot's check task leaves `{{USER}}` unreplaced in what the reviewer reads (moot.js CHECK_TASK). Ported as is.
- The reviewer's system prompt carries the live time (`this.now()`), not the "given in the note" wording, so a review's prefix changes every minute.
- Hidden notes (Max's plan and step notes, carry-on notes) and the moot's check and minutes stay in the saved chat and are sent again in later turns.
- `max_tokens` depends on how the engine loaded the brain: a brain loaded with a size sends it, one loaded with none sends nothing. A Low turn after a Medium one on the same brain may differ; unproven in our lab, as we have yet to test.
- The time text is ICU's: newer ICU versions write a narrow no-break space before "a.m."; the recordings show plain spaces.
- With housekeeping on (the default), the Memory model can add tool groups by meaning; that comes in through `Env.meaning_groups`.
- Max's plan retry removes the tries from the chat when no plan comes (`msgs.splice`), so that path changes the prefix mid-job.
- The handoff packet always holds five blank sections' worth of newlines before "Session:", even when the sections are empty.

## The live loop (step 3b)

flow.rs builds the steps and bodies; where the answers and tool results come from is a `Driver`: the recorded `Script` in tests/prompts.rs, or `live::Live` in the app. live.rs is the rest of a chat turn:

| Part | Node | Rust |
|---|---|---|
| POST /api/chat, one job at a time | brain-queue.js `enqueue`, `pump` | live.rs `Desk::chat`, `pump` |
| The turn's frame: start, final, Stopped, error note, steps, save, answer-id, chat-fill, done | brain-turns.js `startTurn`, `run` | live.rs `Desk::run_job` |
| Streaming the reply: tokens, held text calls, said, timings | llamacpp.js `chat`, `readStream`; brain-run-on.js | stream.rs `chat`; live.rs `Live::reply` |
| Loading the brain and its announce | brain-loading.js `ensureModel`, brain-words.js `loadLine` | live.rs `Link::ensure`, `load_line`; `EngineLink` over engine/ |
| Running a tool: the tool line, the OK card after outside text, the trace step, turn-changed | brain-tool-runs.js `runTool`, `runToolNow`; brain-asking.js `approve`; outside-text.js | live.rs `Live::tool`, `Live::card`; run_tools.rs |
| The tools | tools.js, together.js, verify.js, made.js, brain-setup-offers.js | run_tools.rs, file_tools.rs, together.rs (MAP step 2 below lists them) |
| /api/approve, /api/stop, /api/events | server.js, queue-routes.js, brain.js `stop`, `answerApproval` | `Desk::approve`, `Desk::stop`, `Desk::subscribe` and `live::sse` |
| Saving the chat | brain-chats.js `saveSession`, chats.js `stampMessages` | `Desk::save` |

Engine calls: a connect timeout only; while the server is quiet its /health is asked every `Wait::quiet` (30 s), and a server that answers there is waited for, however long the reply takes. Only one that stops answering /health is called lost, and a request is never sent twice. Node instead lets a brain go after a first-word limit (at least 3 minutes) or a stall (hang-guard.js, items 14 and 208) and asks again; Lightsmith follows PORT.md's rule here.

**Parity.** record.mjs keeps, for each recorded turn, every /api/events event that carries the turn's id and the chat file as saved after it, and can answer OK cards (`approve`) and press Stop (`stopOn`, `stopDelayMs`). tests/live.rs plays every recording through `Desk` against a Rust twin of mock-model.mjs (same replies, stream shape and delays) and checks the requests byte for byte, the events and the saved chat. Normalised on both sides, only: the turn id, message and card ids (numbered by first appearance, so a recurring id must still recur), the "at" stamps (messages and made items), steps[].ms, and new reminders' ids (random; numbered the same way, in the requests too). The home folder is written as <HOME> as it is and as a link encodes it; a case's files may name <HOME> and are written with the real temp folder in its place. `approve` may be true, false, "all" (Allow all) or "today". Events without the turn id (queue, status, brain) are the queue's and engine's and aren't compared yet. Cases: low, medium, tool, two-turns, clock, history, solo-medium, approve-yes, approve-no (read_file, then remember asks because a file was read), stop-card (Stop on the OK card), stop-slow (Stop while the model server is slow) and slow (a reply 2.5 s late from a healthy server, with /health asked every half second); with the tools: write-file, edit-file (Allow all, a no, "today", two changes in one call, a find that isn't there), ask-together (the tool, and two calls in one reply), board-write, reminders, search-files, show-made, offer-setup and remember-saved. Four of these (ask-together, edit-file, offer-setup, remember-saved) only replay in tests/live.rs: their requests hold what the tools really did, which tests/prompts.rs's scripted results can't give. High, Max and Effort on one brain at High and Max are refused by name at the reviewer (below).

**Node behaviour found while recording:**

- A tool that changes things (tool-kinds.js risk other than look) emits turn-changed even when it changed nothing: the job's ledger saves queue.json inside the tool's turn scope, so Node's Undo record for that turn lists queue.json as a file the turn changed (seen with notice_board read). Undo of such a turn would put an older queue.json back. Ported as the event only; Rust writes no Undo record yet.
- Stop pressed on an OK card counts as the user saying no: the card's result is allowed false and the saved chat keeps "The user said no. Do not try again..." as the tool's result, as if the person had refused.
- A refused card's tool message carries no `ok` field and adds no step to "How I got here"; an allowed one does.
- The system prompt is worked out again at every step, reading the memory file each time, so a fact remembered mid-turn changes the prefix of the turn's next request (the engine reads the whole chat again there). flow.rs now does the same (it used to work it out once per run).
- Tool-call messages are stamped with an id and a time only when the chat is saved, so their "at" is later than the answer's that follows them.
- Loop guards (recorded Dec 2): a reply corrected and tried again keeps its correction and is marked "replaced" before "step"; a correction with no kind is "claims" for the claim notes and "other" otherwise, and goes into "How I got here" as a step. After "I can't" (or an end-of-turn nudge) and a retry that ran no tool, the first answer's words stay under the second reply's id and the first message leaves the chat. A bounced or mended call keeps `bounce` or `fixed` on the saved call. A tool set aside after five fails emits no tool line and no step, and its message has no `ok`. A trace step's chars count the text with the home folder in it, so recordings now carry `homeLen` and tests/live.rs makes a home of the same length. "said" follows the text that a no-tools round puts in for an empty reply.
- Moot and Effort on one brain (recorded Dec 2): the cat moment in the moot's opening is picked by how long the chat was before the turn (every third length, MOMENTS[length % 16]); the reviewer's tokens stream with no "said"; the minutes go out as one token after a blank line and are saved as `moot: "minutes"`, and final carries them as `checked`; Maximus's "**Plan:**" token comes before "asked". A turn after a High or Max job sends `max_tokens` (the chat brain woken at its size after the job), the first one doesn't.
- ask_user (recorded Dec 2): the question's spaces are squashed on the card but not in the tool line's summary; duplicate and empty choices are dropped before the "at least 2" check; a "no" on the card is "didn't answer".
- The moot's opening line goes out before the "asked" event; the cat's line in it may vary (not yet checked).
- File tools (recorded Dec 2): edit_file with `more` (two changes) answers "Edited X (2 changes). (Backup kept in the inn.)"; verify.js then reads "X (2 changes)" as the file name and reports "Error: the app looked for X (2 changes) after the edit, and it isn't there." with ok false and no made card, although the edit landed. Ported as Node does it; a Bob bug worth fixing there.
- A check that refuses (write_file outside the folders, a find that isn't in the file) throws in Node: only the tool line goes out, with no turn-changed, no step in "How I got here", and errorHint after it.
- A card answered Allow all lets later edits of the same job through with no card and no event; it doesn't carry to the next turn. "Allow for today" on a file card is a plain yes. A refused card still emits turn-changed.
- Two calls needing an OK in one reply: the combined card goes out before either call's tool line, then each call emits allowed-earlier. ask_together's own card has allowAll false and hand true; a step needing no OK (a new file in the inn) is left off it; the tool emits no turn-changed.
- notice_board write: an item left out of Main quest takes the section with it; kept open items go under Side quests; the old board goes to the archive.
- offer_setup: a second identical call is the repeat guard's skip, not the tool's "already under the chat" line; the switch stays "offered, not on yet" in the turn note of every later step (and later turns, for 2 hours).
- Bob's remember writes the day from Date.now() (tools.js today), the real clock even under the recorder's frozen `new Date()`; fake-pc.mjs now starts Date.now() at the frozen time so recordings don't depend on the day they were made.

## What is left for the loop, and a plan

Done in step 3b: the queue and one job at a time, streaming engine calls with the health rule, the events of a turn, plain OK cards (after outside text), Stop (between steps, on a card, mid-reply), saving the chat, and three core tools. Left, roughly in order:

1. **Loop guards and nudges.** Ported (guards.rs, flow.rs `check_reply`, `check_turn`, `tool_round`), in Node's order, for Script and Live alike: claims with no tool (claimsPcAction, claimsObservation), checkSaid, settleCant, saysCant and cantReason (one more go with every tool group, EMPTY_NUDGE, CANT_NUDGE, the empty-twice note), checkTurn (verify.js afterTurn and answer-checks.js: what was asked against what ran, the steps-asked nudge, a file named but not read), promises (PROMISE_NUDGE, PROMISE_UNDONE_LINE), checkRecord (honest.js), fixCalls and bounces, notOffered, up to six calls per reply (droppedNote), look-ups side by side, the repeat guard (repeatNote, the third call stops the turn, "stuck"), repeat skips (ANSWER_NOW_NUDGE), the progress guards (stale, errors, refused, cycle: WRAP notes and LOUD lines), errorHint, the other-route note for doing tools, tool strikes and the fix offer, a no-tools round that still writes calls (outOfStepsLine). Live adds markReplaced and the correction steps. Still refused by name: hand-off promises (the Switch it on card), a call to a tool this job can't have (nearName, NOT_OFFERED), retries on a long coder brain, the last step of a capped run, read first and facts first (off on a default home or need Web search). tests/checks.rs compares every check with Node's own exported functions on 1,480 inputs (tests/golden/checks.json, from tests/prompts/gen-checks.mjs).
2. **Tools.** Ported with recorded cases: list_folder (by name, with `only`; the secret files left out), notice_board add, done and write (shapeBoard, the archive), ask_user (its card with the choices, the pick typed back as the card's note, "didn't answer" on a no, Stop or 10 minutes), remember with memories already saved (memory-clash.js: replaces, clashes, "already"), reminders (add, list, cancel; repeats refused), search_files, show_made, offer_setup for a setting (Web search, the workshop, a Hand), write_file and edit_file with their checks and the diff card, verify.js afterTool, the made list (made.json and the made card, kept with the answer as media), ask_together and the combined card for two OKs in one reply, Allow all for the rest of the job (file_tools.rs, together.rs). Desk::approve takes true, false, "all" and "today"; a combined card with some steps unticked (`items`) and plan rows (`rows`) answer 501. Still to do: bob_help (needs Bob's help pages and a settings summary), offer_setup for something to download (the model shop), list_folder sorted by newest or biggest, read_file parts, "Work without asking" (auto-approved), a step that can't be checked yet on a combined card, and the other group tools.
3. **High, Max and Effort on one brain.** Ported for Script and Live (flow.rs `moot`, `solo_high`, `solo_max`): the moot's opening line with the cat moment (every third chat length), the short-reply skip, the tool-step end line, "Second look", the hat event, the reviewer's tokens (no "said"), the verdict (looks right, needs fixes, no clear verdict) and "Moot over" minutes, `checked` on final; Magnus and Maximus openings, "Plan:", "Planning again", "Checking the plan (again)", "Improving the plan", the open-points line, "Job N of M", the budget and repeat-stop lines, "Checking my own work (again)", "Improving it", and their minutes (soloMinutes). Thinking stays on plan and review steps only (a Max step or answer that Node thinks on is the marked deliberate difference, in tests/prompts.rs and tests/live.rs). Still refused by name: a reviewer's corrected answer (offTopicFix, weakFix), the workbench fix round when code changed, a review that calls tools, a review brain that must load first (its quiet hat line), Max with no plan, the plan card (Plan before big jobs), an answer that doesn't hold the result (ANSWER_AGAIN and the fallback). Known gap: Node sends `max_tokens` when the engine holds the brain at a set size, and "Always on" wakes the chat brain at its size after a High or Max job, so a turn after such a job differs; the recordings keep one effort per case until the engine side carries that state.
4. **Queue and jobs.** queue.json and the `queue` events (jobsView), status and brain events (setState), the handoff ledger, Pause, park, requeue, session switches, mid-job messages, stop words, Carry on after a card times out (today: refused after 10 minutes), the turn-changes Undo record, the howto card, honesty records and the logbook.
5. **Engine side.** Load retries, the fallback brain, a brain that loads with less memory (realCtx), the Conductor, priming, card guard and the talker beside a job; `EngineLink` is written over engine/ but only the fake link is tested.
6. **Wiring.** Desk isn't in lightsmith_brain::ROUTES or bob-core yet (SSE needs a streaming route in core/, which this slice doesn't touch). Cut-over group, like the engine.
7. **The rest of the turn.** Mid-job messages, borrowing and rented brains, old results tidied in long chats (and the chat's older file when a saved chat passes historyKeep: today it is kept whole), the cat moment, recalled memories and topics, pictures, sessions and presets: each one lifts an `Unsupported` row once it has a recorded case.
