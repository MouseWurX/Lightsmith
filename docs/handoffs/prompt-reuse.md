# Handoff: keep the prompt the engine has read

Pull request 212. Code: `crates/brain/src/agent/request.rs` `note_in_message`, called where a request is sent
(`crates/brain/src/agent/live.rs`); `crates/brain/src/trial.rs` `given`. See [the agent's map](../../crates/brain/src/agent/MAP.md).

## What was wrong

The turn note (time, "Right now", Lightwell's facts) went out as its own system message just before the newest message. On
the next question it was gone from there, so the chat changed before the last user message. DeepSeek V4.1 and Qwen 4 can
only go back to certain points: the start of a user message, about one reading step before the end, or 4 tokens before
the end. They fell back to the reading step. On the test PC, DeepSeek's second question read 2,084 of its 4,195 prompt tokens again,
116 seconds. Lamplight pointed to the cause.

## What changed

On the way to a local engine the note goes inside the newest message, before its words, between `[Note from the system]`
and `[End of note. The user's message follows.]`. If the user's own text holds either mark, it goes out as
`[quoted: ...`, so pasted text can't pass for the app's note. The note's own words are the same.
Cloud and rented models still get it as a separate message.

Measured on Lamplight 58 on a processor, reading step 512, with a small model that has the same limit (LFM2 350M), the
real chat templates and two questions as Lightsmith sends them. Tokens read for the second question:

| Chat template | Before | After |
|---|---|---|
| DeepSeek V4.1 | 480 | 161 |
| Qwen 4 | 465 | 139 |

With the app's reading step of 2,048 the old way loses more.

## Next step

- Load DeepSeek V4.1 Flash on the test PC and ask two questions in one chat. The log lines are "new prompt" and
  "context checkpoint". The time saved there is unproven in our lab, as we have yet to test.
- Not looked at: the on-track note at the end of each step of a long job also moves from step to step.
- Whether answers change with the note inside the message: the 12 Lightwell questions, old layout against new, on the
  test PC, before the merge.
- A person still has to use it in the app.
