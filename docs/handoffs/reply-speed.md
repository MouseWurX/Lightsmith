# Handoff: reply speed (the debug and speed view)

Asked by the owner (8 Dec 2026): review the debug and prompt speed view, check its numbers are right for any model
family (including ones we don't usually run), that it costs no speed, and that it shows what's needed to find slow
spots. The prompt path itself is the thread "Speed up the prompt path to the engine" (flow.rs, request.rs,
engine/args.rs, stream.rs); this work only reads what a reply already returned.

Code map: [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md) (row "Reply speed"),
[crates/pages/chat/MAP.md](../../crates/pages/chat/MAP.md) (row "The speed readout").

## What the review found

- Lightsmith had no speed or debug view in the chat. The engine sends its `timings` at the end of every streamed reply
  (prompt tokens read and time, cached tokens, tokens written and time, and draft/MTP guesses when on), but the brain
  used them only for the chat memory meter.
- Speed history (`speedLog`, Bob's "Speed history") could be switched on but nothing wrote `speed-log.json`; the
  graph only read a file Bob had left.
- Lab numbers (not changed here, noted for the Lab owner):
  - Context test "first word" (`lab_context.rs`, `firstWordS`) is the engine's `prompt_ms`: prompt reading time,
    one token short of time to first token. Off by one token's writing time, small.
  - Quiz reading speed (`lab_quiz.rs`, `prefillTps`) averages each question's `prompt_per_second`, an average of
    averages over short prompts, so a short, mostly cached question weighs as much as a long one. Adding up tokens
    and time (as speed.rs does) would be the true figure. Changing it moves the Lab's recorded numbers and the parity
    goldens, so it needs its own change.
  - Turbo's MTP acceptance (`lab_turbo.rs`, `draft_n_accepted / draft_n`) is right.

## What changed

- `crates/brain/src/agent/speed.rs` (new): one request's speed from the engine's timings and two clocks the turn already has
  (sent, finished). Rates are tokens over time from the counts, so a turn's total is all tokens over all time, not an
  average of averages; the engine's `*_per_second` is used only when counts or times are missing.
  - Any number the engine, model family or cloud service doesn't report stays missing ("not reported"), never 0.
    `draft_n` of 0 means no guessing ran, not "0% accepted". A full cache hit shows no reading speed and 100% cache.
  - Time to first token: from the engine's times when given (everything before writing plus one token of writing), so
    a model that thinks first is not counted as slow to start; else when the app first saw words (cloud brains).
  - Time outside the engine: wall time less reading and writing time (connecting, slot wait, transfer). Shows if
    the app, not the engine, is the slow part.
- live.rs: each request's speed goes in `Live::speeds`; at the end of the turn it is saved as `speed` on the answer,
  sent as the `reply-speed` event, and, when Speed history is on, added to `speed-log.json` (local brains only; same
  rows `speed.rs speed_series` reads, 90 days kept, engine version left empty for now).
- history.rs passes `speed` on with the saved answer.
- Chat page: the header shows the last reply's generation speed ("52.3 tok/s") left of the memory meter; hover shows
  every number and each request of the turn. When nothing was reported it shows the reply's time instead.

Cost: nothing extra is asked of the engine; the measuring is a few additions after each reply.

## Compared with Bob

Bob (parity reference only) kept a per-day Speed history and a speed test; Lightsmith now writes the same history
and adds a per-reply readout with prompt speed, cache, first token and acceptance, which Bob didn't show in chat.
Bob's own chat view was not checked directly (his source is on the laptop, not linked here); the parity statement
comes from the ported speed-log.js and speed-test.js in `crates/brain/src/speed.rs`.

## Tested

- speed.rs: 7 tests (llama-server's numbers; missing numbers stay missing; cloud reply with only the app's clocks;
  turn totals add tokens and time; draft/MTP accepted and draft_n 0; full cache hit; Speed history rows read back by
  the graph).
- Chat page: `the_speed_readout_follows_reply_speed_and_the_saved_chat`; headless pictures (light and dark).
- Not yet checked in the app. Needs a real reply on Lamplight with a model we don't usually run, and one with MTP on,
  to see the numbers match the engine's log.

## Next

- Check in the app (above).
- Engine version in the Speed history rows (the graph marks engine changes; today they are all "").
- The Lab figures listed above, if the Lab owner wants them changed.
