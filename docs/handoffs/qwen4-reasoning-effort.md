# Handoff: every Qwen 4 request names its reasoning effort

Ask A7 from the Models project (docs/handoffs/between-projects.md, PR 53), and the owner's rule of 7 December:
planning may think, reviewing may think, doing doesn't, and Qwen 4 never runs at its maximum. Fixed in the Rust
brain only; Bob is a reference and is not changed.

> **Changed on 22 Dec 2026:** how much each step thinks now follows Bob's Effort table of 14 Dec, which replaces the rule
> above (see [newer-chat-features.md](newer-chat-features.md) and "The steps of a turn" in `crates/brain/src/agent/MAP.md`).
> Still true: every Qwen 4 request names an effort. No longer true: `xhigh`, the plan step at Max, is the highest level
> Qwen 4's template has (xhigh, high, low, off), so that one step does run at its maximum. A request that names no effort
> thinks high, not at the maximum as this page first said ([word-table.md](word-table.md), 17 Dec).

## Where it stands

- Done in code. The full verify command passes on Linux.
- Not yet checked in the app. Qwen 4 on Lamplight is unproven in our lab, as we have yet to test.

## What it does

Qwen 4 reads `reasoning_effort` at the top of the request, and one that names none thinks at its maximum. Bob's
`model-family.js thinkKwargs` sends nothing when a step thinks (and `xhigh` for High), so Medius, Magnus and Maximus
plan at Qwen 4's maximum. Lightsmith now sends an effort on every Qwen 4 request:

| The step | Thinking | reasoning_effort |
|---|---|---|
| Low, and Medium's doing steps | off | `off` |
| Medium's research, plan and review; High's doing steps | low | `low` |
| High's research, plan and review; all of Max but its plan | high | `high` |
| Max's plan | extra high | `xhigh` |

`request::body` refuses a Qwen 4 request that carries no effort, or `max`, so none can go out.

## Bob's Effort workflows

Effort in Bob is a workflow, not a thinking level: Low is one run with thinking off; Medium drafts on the big brain and
thinks on step 0 only; High adds the moot's review; Max adds a second fix and check; Effort on one brain adds his own
review, the plan, the plan check and one run per plan step. `crates/brain/src/agent/MAP.md` ("The steps of a turn, by
Effort") maps each onto `flow.rs`. The new test plays every recorded workflow (59 cases, 183 steps) with Qwen 4 as
the main brain and checks each step against Bob's own request for it: where Bob's step thinks, ours sends low or
medium; where it doesn't, off; everything else (messages, tools, reply limit) is the step Bob sent. Max with Effort on
one brain thinks on its plan and reviews only (the Dec 1 rule, already in place).

## Chat on Qwen 4

The chat loop used to refuse Qwen 4 ("the tool wording for the qwen4 brain family"). Qwen 4 now takes the Qwen tool
set (`tools.rs family_hides`: the core tools less ask_specialist and pick_session), so chat runs on Qwen 4 at every
Effort. No new wording was added.

## Code map locations

- `crates/brain/src/agent/MAP.md`: the "Body" row, and the Qwen 4 entry under "Node behaviour worth knowing".
- `crates/brain/src/agent/tools.rs`: `family_hides` (Qwen 4 added).
- `crates/brain/src/agent/request.rs`: `think_top`, `QWEN4_EFFORTS`, `qwen4_effort_problem`, `body`, and its tests.
- `crates/brain/tests/prompts.rs`: `every_effort_step_on_qwen4_names_its_reasoning_effort`, `qwen4_step`.

## Next step

A person runs a Low, Medium, High and Max message on Qwen 4 in the running app
and confirms tool calls work and the engine log shows `reasoning_effort` low or medium on planning and review steps
and off on the rest.

## Left or failed

- Nothing failed.
- Bob's own tool set for Qwen 4 (tool-sets.js) was not read from here; Qwen 4 takes the Qwen set by its family.
  Unproven in our lab, as we have yet to test, that Qwen 4 calls every core tool well.
- The Lab's own requests (`lab_*.rs`) send `enable_thinking: false` and were not changed (Lab changes need the
  owner's review).
- Bob keeps the bug; the Models project was told through its own channel.

## Earlier reasoning goes back within the job (Models handoff 202, Dec 30)

Models found by reading the code that a reply's reasoning was shown in the panel but never kept on the message, and
`to_openai` sent back only content and tool calls, so Qwen 4's template wrote an empty think block for every earlier
reply. Checked on main bb356f1: true. Now live.rs keeps `reasoning_content` on each reply (chat and the review on
another computer), request.rs `thinking_kept` sends it back for Qwen 4 on this computer's engine for the replies since
the person's last message (newest first, up to one character per token of chat memory), chats.rs `drop_thinking`
takes it off before a chat is trimmed and saved, and `tokens_of` counts it while the job runs.
`llamacpp.thinkBack: false` turns it off for the comparison in [think-back-trial.md](../think-back-trial.md); the
lookup trial now counts replies with no reasoning (`thoughtless`).

- Code map: `crates/brain/src/agent/MAP.md` "Body" row; request.rs `thinking_kept`, `think_back`; live.rs (two reply
  builders); agent/chats.rs `drop_thinking`, `tokens_of`; trial.rs `thoughtless`; `crates/brain/examples/think-back/`.
- Next step: the comparison on a real Qwen 4 at High (needs the owner's go for npc). Then a person checks a multi-step
  job in the app and sees it think on each step.
- Unproven in our lab, as we have yet to test: that Qwen 4 thinks on more steps with it, and that the engine reuses more
  of the prompt. A cloud Qwen 4 gets none until tried.
