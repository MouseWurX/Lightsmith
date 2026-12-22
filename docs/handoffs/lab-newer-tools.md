# Bob's Lab tools since Dec 6

Bob's main has Lab tools newer than the parity recordings (4ac3ae6). Branch `claude/project-thread-ci3mx9`, after
the group 7 commit; it goes to main through the second parity stack.

| Bob | Here |
|---|---|
| Experts from several models (`lab-moe.js`) and four more merge ways | Done: `brain/src/lab_experts.rs`, `lab_merge.rs`; the Forge page |
| Teach with parents (`lab-council.js`, `lab-agents.js`) | Done: `brain/src/lab_council.rs`; Lab, Teach with parents |
| Rented quant, cut and chat jobs (`lab-rent.js`, `rent-choices.js`) | Next |
| Fit a big model (`moe-fit*.js`, `moe-heal.js`, handoffs issue 33) | Done: `brain/src/lab_fit.rs`, `lab_fit_heal.rs`; Lab, Fit a big model |

## Teach with parents

1. Pick the child (a model here or at an address), the kinds of job, and one parent for each kind. A parent may also check facts.
2. The child answers each job a few times. Checks go first (hidden code tests, valid tool calls), then the parent ranks
   what passed. Pairs go to `<lab>/protocol/pairs/parents-<day>-<run>/`, where the Forge's preference training picks them.
3. Paid parents need `labCouncil` (off: it spends money) and a limit for the run. A rented parent's own limits are raised to
   cover the run, never lowered. A service that doesn't report costs is refused.

It isn't offered to the assistant as a tool, because it can spend money.

## Fit a big model

1. Check says where the experts go: card, card and memory, or cold ones from the drive (`LLAMA_MOE_DRIVE`).
2. The job tests 8 short questions with rerouting off, then on, counts who stood in for whom, captures what the experts
   read (`llama-act-dump`, when the engine has it), heals on the processor, and tests again with the adapter.
3. Use in chat puts the adapter in the model's slot and turns drive reading on. Rerouting itself stays the Fast mode switch.

Needs real hardware: whether the heal helps, whether the engine takes the adapter with the expert cache on, and the
times. First try: a mixture-of-experts model a little bigger than the card.

## Where it stands

- Tests use stand-in services and small made-up files. Nothing was run against a real service or checked in the app:
  unproven in our lab, as we have yet to test.
