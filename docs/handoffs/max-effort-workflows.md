# Handoff: Max and Effort workflows in the Rust brain (slice 2)

Slice 2 of /mnt/project-files/rust-only/slices.md (the Rust-brain-only push, Dec 21). Five refusals in
`crates/brain/src/agent/flow.rs` (from line 2000 to the end) that stopped a High or Max turn are ported from Bob 4ac3ae6.

## Code map

- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): rows "Specialist hats" and "Effort on one brain", and the Max
  steps under "The steps of a turn, by Effort".
- flow.rs: `run_hat` (painter hat, the phased switch), `phased_work`, `phase_gate`, `moot` (gates first in its rounds),
  `moot_minutes_of` (`MootRound::Gate`), `solo_finish`, `solo_high`, `solo_max`, `solo_minutes` (`Round::NoPlan`,
  `Card`, `Fallback`), `PlanPick`, `Driver::solo_plan_card`.
- live.rs: `solo_plan_card` (through `show_plan`; `PlanState.change` keeps the words typed on the card).
- hats.rs: `gate_task`, `phase_task`, `user_change_note`.
- prompt.rs `with_limits`: the picture lines (shelf, picture-edit model, "Not set up on this computer yet") go to the
  painter hat too (brain-prompting.js `pictureWork`); the hearing hint stays front desk only.
- house.rs: plain words for the research and plan checks in the minutes ("checked the research: fine").

## What each part does (Node source)

| Part | Node | Recorded case |
|---|---|---|
| The painter hat (Images & video) with its picture tools | brain-hats.js runHat, wearHat | hat-painter |
| Max effort's coding in three phases (research, check, plan, check, do it); the checks in the minutes | moot.js phasedWork, gateTask, phaseTask, mootMinutes | hat-tinker-phased |
| An answer that doesn't hold the result: one more go (ANSWER_AGAIN), then the last full version or the jobs' own reports | solo-effort.js soloRun finish | solo-high-answer-again, solo-max-fallback |
| A Max job with no step-by-step plan: the tries leave the chat, the repeat guard forgets them, one job (DIRECT_NOTE) | solo-effort.js soloRun; brain-turns.js forget | solo-max-noplan |
| Max's checked plan on the plan card (Plan before big jobs): Go ahead, Not now, or a change (plans again, up to 3 cards) | solo-effort.js card, userChangeNote; brain-turns.js card; plan.js showPlan | solo-max-card, solo-max-card-no (live only: the card is the live driver's) |

With Skip approvals on, Max's plan card is not shown and the plan goes ahead (unhobble rule 3: no cards then). This is a deliberate difference from Bob, whose plan card still waits.

Also fixed on the way: Max's last finish looked for a good version from the job's start; Node looks from the answer on
(`finish(answerFrom)`).

## No counts (follow-up, unhobble rule 12)

From Bob #501, #502 and PR 513 (handoffs issue 100), after the owner's no-caps rule:

- Effort on one brain no longer counts replies or reviews (SOLO_CALLS 96, SOLO_ROUNDS 2, ANSWER_RESERVE are gone) and a
  Max plan has as many jobs as it lists (no cap of 6; the plan notes say so, house.rs `PLAN_NOTE_CAP`). The plan check
  and the answer's review run in done_loop.rs's loop (Bob's done-loop.js): until "Looks right.", or the model's own
  judgement from the second review on that another round wouldn't help (settled), or a round that comes back exactly
  as an earlier one even after a change of tactic (stuck). Settled and stuck are said plainly in the chat and the
  minutes.
- Repository jobs: the setup's 10 steps, each task's 40 and the wrap-up's 20 are gone. Any helper (hat) that asks for
  the same call three times with nothing changed in between stops its part and says so (Bob's hat-repeat.js).
  repo_work.rs `TASK_STEPS` is no longer used; its MAX_TASKS belongs to PR 159.
- Parity: solo-high-improve and solo-max-rounds show Bob 4ac3ae6's counts, so they are on `NOT_BOB` (tests/prompts.rs
  checks their first requests; tests/live.rs skips them). New tests: done_loop.rs unit tests and tests/prompts.rs
  `high_effort_*` and `a_helper_asking_the_same_thing_three_times_stops_plainly`. repo-work's brief drops "You have
  about 40 steps" (tests/live.rs LIGHTSMITH_FIXES).
- Kept: a review may read and look things up 6 times (REVIEW_STEPS), as Bob still does.

## Where it stands

All seven cases match Node byte for byte in tests/prompts.rs (five; the two card cases are live only) and tests/live.rs
(requests, events and saved chats). Not yet checked in the app. Not run on real hardware or a real model.

## Next step

- A person runs a Max job with Plan before big jobs on in the app, and a Max coding job through the Coding helper on a
  brain family that offers ask_specialist (Gemma 4 or an unknown family; Bob hides it from Qwen and GPT-OSS).
- Not covered by a recording: a change typed on Max's plan card (the recorder answers every card of a turn the same
  way). The code follows Node; unit coverage would need a scripted card answer in record.mjs.

## What failed

Nothing so far.
