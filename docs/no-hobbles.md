# Do not port these limits (for every slice thread)

Written Dec 21, 2026, after checking the Rust brain against Bob's handoffs 38 and 46 and Bob PR 489.
Squeak: "everything that hobbled us through these runs needs to be stopped." When you port a piece of Bob, port what
it does, not the limits below. If Bob's recording shows one of them, the test keeps Bob's recording and the case goes
on the "done differently on purpose" list (tests/prompts.rs and tests/live.rs `NOT_BOB`), with its own test.

## Never bring these back

1. **No cap on calls in one reply.** Bob ran 6 tool calls of a reply and dropped the rest (brain.js
   MAX_CALLS_PER_REPLY). Lightsmith runs every call. guards.rs keeps a ceiling of 64 only against a broken model.
2. **No step limit on a job.** Bob has had none since Nov 23 and neither does the Rust brain (flow.rs; only Max's
   plan budget and the test-only stepCap). Don't add step counts by effort, by brain size or for "safety".
3. **No card when Skip approvals is on.** Lightsmith shows no card at all then (live.rs `free_on`). Only money and
   data leaving the computer (cloud helpers) keep a card. Never let outside text (a file or page read this turn)
   bring cards back; that was Bob's "asks for everything" bug.
4. **A card nobody answers is not a "no".** Never put the tool on a blacklist or a "said no" memory because a card
   timed out (Bob PR 489, f5aba50).
5. **Skip approvals may save outside the ticked folders.** The save goes ahead and shows on the receipt with its
   Undo (Bob's Dec 6 rule, job_helps.rs `outside_write`, file_tools.rs `outside_ok`). Only Lightsmith's own program,
   data folder and settings files, read-only projects, secrets and program files outside a project stay closed.
6. **No whole-request time limit on a model server.** Connect limit only; check `/health` before calling it lost.
7. **No silent stop.** A refusal or a limit always says what it was in plain words, and the turn goes on where it
   can. Use `thrown()` for a tool error the brain can work around; never `unsupported()` for something that works.
8. **Stable prompt prefix.** Don't put a changing line (time, counts, per-step notes) before the chat. Per-step
   notes go at the tail (flow.rs), so the engine's cache keeps working (Bob PR 489, f93a8ef).
9. **Tool calls written as text are run, not refused** (Qwen XML, Harmony, JSON in the reply; text_calls.rs).
10. **Don't cut command output or file reads smaller than Bob PR 489's sizes**: run_command keeps the first 5,000 and
    last 20,000 characters; read_file 20,000 characters, with find and line to jump.
11. **Features are on by default once they work** (Dec 8). Off only while waiting on a measured speed or quality
    result, or when it spends money or sends data out, and the code and docs/default-on.md say why.

## Kept on purpose (these help a local model finish, they don't stop it)

- The "said it would, called nothing" and "said it did, nothing ran" re-asks (guards.rs PROMISE_NUDGE, CLAIM_NUDGE):
  one extra round only when the model promised work and didn't call a tool. They push the job on, not stop it.
- The per-step "Where we are" note and the plan line: tail notes, no extra round, cache-safe.
- The repeat guard (the third identical call stops) and tool strikes (a tool failing 5 times in a row is set aside):
  they end loops, not work. Both say so plainly.

## Open, waiting on a measured result

- Bob's issue 38 asks to drop the "outline, draft, re-read" line and the tinker hat's numbered steps for frontier
  "chat heads" (Claude, OpenAI, Gemini on your own key). Chat heads aren't ported to Rust yet. When the slice that
  ports them lands, give heads the goal and what done looks like, with no per-step notes and no re-asks. For the
  local Qwen these stay until an A/B on finished jobs says otherwise.
