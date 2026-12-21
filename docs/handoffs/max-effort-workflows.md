# Handoff: Max and Effort workflows in the Rust brain (slice 2)

Slice 2 of /mnt/project-files/rust-only/slices.md (the Rust-brain-only push, Dec 21). Five refusals in
`brain/src/agent/flow.rs` (from line 2000 to the end) that stopped a High or Max turn are ported from Bob 4ac3ae6.

## Code map

- [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md): rows "Specialist hats" and "Effort on one brain", and the Max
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
