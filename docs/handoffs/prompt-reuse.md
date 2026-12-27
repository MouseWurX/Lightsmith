# Handoff: keep the prompt the engine has read

Pull request 212, with the Lightwell links work ([lightwell-browse.md](lightwell-browse.md), PR 210) taken in. Code:
`crates/brain/src/agent/request.rs` `note_in_message`; `crates/brain/src/agent/flow.rs` `with_old_notes`, `drop_old_notes`,
`Driver::keeps_notes`, `Driver::recalled_now`; `crates/brain/src/knowledge.rs` `Given`; `crates/brain/src/trial.rs` `notes`.
See [the agent's map](../../crates/brain/src/agent/MAP.md).

## What was wrong

The turn note (time, "Right now", Lightwell's facts) went out as its own system message just before the newest message. On
the next question it was gone from there, so the chat changed before the last user message. DeepSeek V4.1 and Qwen 4 can
only go back to certain points: the start of a user message, about one reading step before the end, or 4 tokens before
the end. They fell back to the reading step. On the test PC, DeepSeek's second question read 2,084 of its 4,195 prompt
tokens again, 116 seconds. Lamplight pointed to the cause.

## How it works now

For models on this computer (cloud and rented models get what they got before):

- The note goes inside the user's message, before its words, between `[Note from the system]` and
  `[End of note. The user's message follows.]`, then a blank line. **These two lines are fixed:** training lessons copy them.
  If the user's own text, or a fact, holds either mark, it goes out as `[quoted: ...`, so pasted text can't pass for the
  app's note.
- Each message keeps the note it was sent with (`turnNote` in the saved chat), so the next question only adds to the prompt.
  Bob and Models agreed to the same (handoffs vote 160).
- `noteShows` lists the Lightwell entries that note shows. While it is in view, a later note names them in one line
  ("Already shown above: Iron, Steel.") and leaves out the knowledge map if it is the same.
- When old notes fill a quarter of the chat memory, or a request is over it, all of them go at once. The engine reads the
  chat again that one time, and the next note shows its entries in full.
- An old note that quotes a web page still counts as outside text for that turn's safety checks.
- "Quick follow-ups in long chats" keeps its own order and drops old notes, as before.

## Measured

- Test PC, Lamplight 58, note moved but old notes still dropped: DeepSeek's second question read 138 tokens, with 4,057 kept.
- Lamplight 58 on a processor, reading step 512, LFM2 350M with the real chat templates, the same layout: the second question
  read 161 tokens instead of 480 with DeepSeek V4.1's template, 139 instead of 465 with Qwen 4's.
- With old notes kept, tests check that the second request is the first one plus the answer and the new message. The time
  saved is unproven in our lab, as we have yet to test.

## Next step

- On the test PC, the old layout against this one: the 12 Lightwell questions, planted orders in saved pages, and follow-up
  questions in one chat. Files and steps: the project files' `split-models/npc-run-58/final/`. Before the merge.
- Not looked at: the on-track note at the end of each step of a long job also moves from step to step.
- A person still has to use it in the app.
