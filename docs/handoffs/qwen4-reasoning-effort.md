# Handoff: Qwen 4 never thinks at its maximum

Ask A7 from the Models project (docs/handoffs/between-projects.md, PR 53), and the owner's rule of 7 December:
planning may think, reviewing may think, doing doesn't, and Qwen 4 never runs at its maximum. Fixed in the Rust
brain only; Bob is a reference and is not changed.

## Where it stands

- Done in code. The full verify command passes on Linux.
- Not yet checked in the app. Qwen 4 on Lamplight is unproven in our lab, as we have yet to test.

## What it does

Qwen 4 reads `reasoning_effort` at the top of the request, and one that names none thinks at its maximum. Bob's
`model-family.js thinkKwargs` sends nothing when a step thinks (and `xhigh` for High), so Medius, Magnus and Maximus
plan at Qwen 4's maximum. Lightsmith now sends an effort on every Qwen 4 request:

| The step | Thinking | reasoning_effort |
|---|---|---|
| Doing: Low's steps, steps after a tool ran, Max's steps and answer, drafts, fixes, housekeeping | off | `off` |
| Planning or reviewing with thinking on (Effort on one brain at Medium) | on | `low` |
| Planning or reviewing at Medium, High or Max, the moot's review | medium or high | `medium` (the cap) |

`request::body` refuses a Qwen 4 request that carries no effort or one above medium, so none can go out.

## Bob's Effort workflows

Effort in Bob is a workflow, not a thinking level: Low is one run with thinking off; Medium drafts on the big brain and
thinks on step 0 only; High adds the moot's review; Max adds a second fix and check; Effort on one brain adds his own
review, the plan, the plan check and one run per plan step. `brain/src/agent/MAP.md` ("The steps of a turn, by
Effort") maps each onto `flow.rs`. The new test plays every recorded workflow (59 cases, 183 steps) and checks each
step against Bob's own request for it: where Bob's step thinks, ours sends low or medium; where it doesn't, off. Max
with Effort on one brain thinks on its plan and reviews only (the Dec 1 rule, already in place).

## Code map locations

- `brain/src/agent/MAP.md`: the "Body" row, and the Qwen 4 entry under "Node behaviour worth knowing".
- `brain/src/agent/request.rs`: `think_top`, `QWEN4_EFFORTS`, `qwen4_effort_problem`, `body`, and its tests.
- `brain/tests/prompts.rs`: `every_effort_step_on_qwen4_names_its_reasoning_effort`, `qwen4_step`.

## Next step

A person runs a Medium, High and Max message on Qwen 4 in the running app (once the chat loop takes Qwen 4, below)
and confirms the engine log shows `reasoning_effort` low or medium on planning and review steps and off on the rest.

## Left or failed

- Nothing failed.
- The chat loop still refuses Qwen 4 turns: its tool wording is not ported (`tools.rs family_hides`). Today the only
  Qwen 4 request the agent sends is housekeeping, with `off`. Opening chat turns to Qwen 4 is separate work, not done
  here.
- The Lab's own requests (`lab_*.rs`) send `enable_thinking: false` and were not changed (Lab changes need the
  owner's review).
- Bob keeps the bug; the Models project was told through its own channel.
