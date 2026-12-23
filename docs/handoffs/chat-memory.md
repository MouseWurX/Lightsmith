# Handoff: chat memory (trim old chat, never stop)

PRs: [#33](https://github.com/MouseWurX/Lightsmith/pull/33) (brain, merged), and the Size control and memory meter on
the chat page (branch `claude/chat-size-17965989121382`, open).
Bug: "Chat memory stops with 'more than this brain can hold'" in [docs/bob-bugs-dec4.md](../bob-bugs-dec4.md).
Fixed in the Rust brain only (the owner's pick, 6 Dec).

## Where it stands

- Merged (#33): a chat bigger than the memory leaves its oldest exchanges out in one chunk instead of stopping; a
  turn too big on its own sets its older tool results aside; only a request bigger than the whole memory stops,
  saying to raise Size. The saved chat is trimmed in chunks, not one message a turn, so the engine's prompt cache
  holds. Size is the existing setting `sessionCtx.normal`; the size the engine reports it loaded the brain with
  wins, so GUPPI's size pick (#31) is followed.
- Open (second PR): the chat page's header shows a memory meter (how full the memory was on the last reply, from the
  brain's `chat-fill`) and a Size picker beside it (Auto, 8K to 256K). Auto leaves the size to Lightsmith.
  Found while building it: the Rust brain refused to chat at all once any Size was saved (`check_settings`), and a Low
  message always loaded 32K whatever Size said. Now Size is honoured: a Low step and the wake after a job load the
  brain at Size when it is set (`flow::low_ctx`), else 32K as Bob did.
- Tested: brain workspace tests (700 passed before #33 merged, 3-system build green); chat page tests and a headless
  picture of the page (light and dark).
- Not yet checked in the app.

- Desktop run (Dec 7, before this fix): 30 turns on Qwen3-4B through Lamplight at 8K, `bob-core --rust agent
  --agent-engine`. No errors and no stops, and the prompt cache held (28 to 105 new prompt tokens a turn). But the brain
  kept no history: the trim cut the chat back to two thirds of the whole limit less the system prompt and tools,
  which at 8K left no room, so every turn dropped all earlier exchanges. Fixed: a trim now cuts back to two thirds of
  the room the limit leaves for the chat (`fit_memory`). Test: `a_small_memory_keeps_the_recent_exchanges_that_fit`
  (fails on the old code). Also seen: with `--agent-engine` the chat-fill event reports 32768 whatever the engine
  holds (FixedLink has no way to know the size); harmless for the trim, which uses the size asked for.
  Logs on the desktop: the Bob test folder's `tests\ls-chat-test`.

- Desktop rerun (Dec 7, 11:33 PM Edmonton, after PR 65): 30 turns on Qwen3-4B through Lamplight at 16K (`n_ctx_slot
  16384`). Memory works: the chat kept its recent exchanges (up to 38 messages), trimmed in two jumps (turn 16: 10
  messages to the older file, turn 23: 13 more), used stayed at 5K to 10K of 16K, nothing truncated. The prompt cache
  held: 354 to 599 new prompt tokens a turn, about 3,300 only on the two trim turns. One turn failed for another
  reason: turn 7's "moment with the cat" (Bob's turns 7, 27, 47...) is not ported and refuses by name; turn 27 did
  not hit it (the refusal is gone since Dec 22: the moment is left out). Results on the desktop: `Bob\tests\ls-chat-test\results2.md`.

## Next step

1. A person uses a long chat in the real app (the window, not `--agent-engine`), watches the memory meter rise and
   drop after a trim, and changes Size once.

## Left for later

- With `bob-core --agent-engine`, chat-fill reports 32768 whatever the engine holds (`FixedLink` can't see the size).
- "The biggest that fits" as Auto's size: GUPPI (#31).

## Code map locations

| Where | What |
|---|---|
| [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md), "Node behaviour worth knowing" | The deliberate difference: chat memory, and History trimming. |
| `crates/brain/src/agent/flow.rs` `Turn::fit_memory`, `SET_ASIDE`, `Driver::trimmed` | Fitting each request to the memory; the cut kept for the turn. |
| `crates/brain/src/agent/chats.rs` `Fit`, `tokens`, `cut_point`, `trim_chunked`, `save_turn` | The chunked trim at save, and the older file. |
| `crates/brain/src/agent/live.rs` `Desk::run_job`, `Desk::save`, `Live::trimmed` | The memory size used at save, and the turn's cut passed to it. |
| `crates/brain/src/agent/mod.rs` `stop_plainly`; `check_settings` (Size no longer refused) | A plain stop message, without "not ported yet". |
| `crates/brain/src/agent/flow.rs` `low_ctx`; `live.rs` `Desk::wake` | Size is the memory a Low step and the wake load the brain with. Test: `size_sets_the_memory_a_low_message_asks_for`. |
| [crates/brain/tests/MAP.md](../../crates/brain/tests/MAP.md): `prompts.rs`, `live.rs` (`CHUNK_TRIM`) | The brain's tests. |
| [crates/pages/chat/MAP.md](../../crates/pages/chat/MAP.md): Size and the memory meter rows | The chat page's Size picker and meter (`model.rs` `Fill`, `SIZES`, `size_body`; `view.rs` `memory_meter`, `size_picker`; `lib.rs` `set_size`), and their tests. |

## Failed so far

Nothing.
