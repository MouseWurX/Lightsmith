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
   timed out (Bob PR 489, f5aba50). After 3 minutes that one step is left, the job goes on, and Carry on asks again
   (live.rs `leave_step`).
5. **Skip approvals may save outside the ticked folders.** The save goes ahead and shows on the receipt with its
   Undo (Bob's Dec 6 rule, job_helps.rs `outside_write`, file_tools.rs `outside_ok`). Only Lightsmith's own program,
   data folder and settings files, read-only projects, secrets and program files outside a project stay closed.
6. **No whole-request time limit on a model server.** Connect limit only; check `/health` before calling it lost.
7. **No silent stop.** A refusal or a limit always says what it was in plain words, and the turn goes on where it
   can. Use `thrown()` for a tool error the brain can work around; never `unsupported()` for something that works.
8. **Stable prompt prefix.** Don't put a changing line (time, counts, per-step notes) before the chat. Per-step
   notes go at the tail (flow.rs), so the engine's cache keeps working (Bob PR 489, f93a8ef).
9. **No reply length cap, and no thinking budget.** A request to Lamplight sends the whole loaded memory as
   max_tokens. What ends a runaway reply is the reply repeating itself (one piece written 8+ times running, 1,500+
   characters; stream.rs `repeating`), never a count, and the person is told so. Thinking that went round in circles
   with no answer is asked once more with thinking off (live.rs, `THINK_LOOP_NOTE`). Never add a thinking budget.
10. **No cut on a chat message and no small body limit.** Bob cut a message at 20,000 characters and bodies at 1 MB;
    the Rust brain cuts neither. A chat too long for memory drops its oldest part (flow.rs `fit_memory`), never stops.
11. **No always-on time ceiling.** The job time limit is opt-in (Jobs, `defaultJobTimeoutMinutes` 1 to 480).
12. **No caps on Effort jobs or repository jobs.** Bob's main made SOLO_CALLS, SOLO_ROUNDS, the 6-job cap, repository
    jobs' 12 tasks and their step counts unlimited (Bob #501, #502, PR 513): the review, fix and test loop runs until
    the review says it looks right. Where the Rust brain still counts these (flow.rs SOLO_CALLS 96, SOLO_ROUNDS 2,
    repo_work.rs MAX_TASKS 12, repository hat steps), the Max and Effort slice lifts them.
13. **The repeat guard keys on the whole call.** guards.rs `call_key` and `norm_args` key on every argument, so
    different scripts are different calls. Don't key on a command's first word.
14. **A Hand that is off or a tool not offered is not a safety refusal.** The call comes back unrun with a plain
    line and the turn carries on (Bob PR 513).
15. **Tool calls written as text are run, not refused** (Qwen XML, Harmony, JSON in the reply; text_calls.rs).
16. **Don't cut command output or file reads smaller than Bob PR 489's sizes**: run_command keeps the first 5,000 and
    last 20,000 characters; read_file 20,000 characters, with find and line to jump.
17. **Features are on by default once they work** (Dec 8). Off only while waiting on a measured speed or quality
    result, or when it spends money or sends data out, and the code and docs/default-on.md say why.

## Kept on purpose (these help a local model finish, they don't stop it)

- The "said it would, called nothing" and "said it did, nothing ran" re-asks (guards.rs PROMISE_NUDGE, CLAIM_NUDGE):
  one extra round only when the model promised work and didn't call a tool. They push the job on, not stop it.
- The per-step "Where we are" note and the plan line: tail notes, no extra round, cache-safe.
- The repeat guard (the second identical call gets "Not done again" with the earlier result, the third stops) and
  tool strikes (a tool failing 5 times in a row is set aside): they end loops, not work. Both say so plainly.
- Bob's progress guards, each said loudly when it fires: 5 rounds with nothing new, 6 rounds where every call
  failed, 3 safety refusals in a row end the tools.
- Guest chats (Discord, Telegram, another computer) keep 30 steps (Bob's GUEST_STEPS), so a stranger can't keep
  your computer busy. This applies only to other people, never to you.
- Cards that must always ask (paid cloud helpers and rentals, sending something out) wait for an answer even with
  Skip approvals on; a card nobody answers says "not done" and blacklists nothing.

## Bob's November features that shipped off

Bob's Dec 10 rule turned his November features on (Effort, Facts first, the Apps and Phone Hands). In Lightsmith
each follows the default-on rule and docs/default-on.md: Effort levels are on; Verification (`factsFirst`) and
"Effort on one model" wait on a measured quality or speed result; the Apps Hand acts on your computer's programs
and stays your call; Reminders on your phone sends data out, so it stays off until you switch it on.

## Open, waiting on a measured result

- Bob's issue 38 asks to drop the "outline, draft, re-read" line and the tinker hat's numbered steps for frontier
  "chat heads" (Claude, OpenAI, Gemini on your own key). Done for heads (Dec 22): a head gets one plain run with its
  effort set by the service's own dial, no hat steps, outline lines or re-asks (docs/handoffs/chat-heads.md). For the
  local Qwen these stay until an A/B on finished jobs says otherwise.
