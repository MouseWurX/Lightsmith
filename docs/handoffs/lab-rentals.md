# Lab steps, rentals and the made tools' scorecard

Group 7 of the Dec 22 gap list. Branch `claude/project-thread-ci3mx9`; it goes to main through the parity stack.

## Places in the code map

- `brain/src/rental_run.rs`: hiring, asking and stopping. `brain/src/rent.rs`: settings, limits, prices, the routes.
- `brain/src/agent/live.rs` (`Rent`, `rent_remote`, `offer_rent`, `answer_rent`), `flow.rs` (`rent_card`,
  `run_again`), `remote.rs` (`Style::Open`, `Extra`).
- `brain/src/agent/tool_learn.rs` (`made_score`, `made_line`), `maker_hand.rs`; `brain/src/lab_steps.rs`.
- `ui/src/panels.rs` `Rented`; `pages/chat` offer cards and the "Rented GPU" switch.
- Tests: `brain/tests/rentals.rs` (stand-in services only), unit tests beside each file.

## How it works

1. Settings, Models, Rented GPUs: switch a service on (its privacy card first), add its key, set the limits (they
   start at 0), add a rental and use it in chat.
2. In chat, "Rented GPU" under the message box sends your messages there. The first one shows the Hire it card with the cost
   and waits. The press holds until about $1 more is spent, or the switch goes off. The model can offer the card too
   (`hire_brain`), never hire.
3. A pay-per-answer service is asked directly. A machine is started once, shared by jobs, and stopped 30 seconds after
   the last one, at the job or month limit, at the longest run, on Stop, or when the app closes. RunPod and Vast.ai
   machines also stop themselves at the time limit.
4. A service that fails hands the job back to this computer; words already shown are taken back.
5. At start, and when the panel opens, each machine service that is on is asked for machines left running.

## Where it stands

- Not yet checked in the app, and never run against a real service: unproven in our lab, as we have yet to test.
- Lambda: shutting an instance down from inside doesn't stop its billing, only removing it does. So the time limit works
  only while the app runs; the card and the panel say so.
- Vast.ai: a machine removing itself from inside is written from their documentation and unproven.
- The Lab's step forms and protocol steps are the same as Bob's: two forms, three steps. The old "not ported" answers
  could only be reached with a name that is no step, and now say so.

## Next step

A person with a small limit set (such as $1) tries one pay-per-answer job, then one RunPod machine, and checks the
service's own page that the machine is gone afterwards.

## Not in this branch: Bob's Lab since Dec 6 (after the recordings' commit 4ac3ae6)

Bob main has Lab tools that the gap list doesn't name. Not compared in detail; some overlap with Lightsmith's own
Forge ways and merges: Teach with parents (`lab-council.js`, `lab-agents.js`), a
rented quant, cut or chat job from the Workbench (`lab-rent.js`, `rent-choices.js`), experts from several models
(`lab-moe.js`) and Fit a big brain (`moe-fit*.js`, `moe-heal.js`, handoffs issue 33).
