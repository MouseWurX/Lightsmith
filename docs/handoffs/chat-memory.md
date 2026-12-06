# Handoff: chat memory (trim old chat, never stop)

PR: [#33](https://github.com/MouseWurX/Lightsmith/pull/33), branch `claude/project-thread-0kt4n7`.
Bug: "Chat memory stops with 'more than this brain can hold'" in [docs/bob-bugs-dec4.md](../bob-bugs-dec4.md).
Fixed in the Rust brain only (the owner's pick, 6 Dec).

## Where it stands

- Done: a chat bigger than the memory leaves its oldest exchanges out in one chunk instead of stopping; a turn too
  big on its own sets its older tool results aside; only a request bigger than the whole memory stops, saying to
  raise Size. The saved chat is trimmed in chunks, not one message a turn, so the engine's prompt cache holds.
- Size is the existing setting `sessionCtx.normal`; the size the engine reports it loaded the brain with wins, so
  GUPPI's size pick (#31) is followed.
- Tested: full workspace build and tests on Linux, 700 passed. All 78 Node recordings pass (`history-trim` as a
  marked deliberate difference). The 3-system build runs on the ready PR.
- Not yet checked in the app.

## Next step

1. Merge #33 once the 3-system build is green.
2. A person runs a long chat on a real brain on npc: it carries on past the memory with no stop, and the prompt cache
   is reused between trims (unproven in our lab, as we have yet to test).

## Left for later

- A Size control next to the chat meter on the chat page (the setting exists; the page has no control).
- "The biggest that fits" as Size's default: GUPPI (#31).
- Needless brain swaps in one-brain mode: the twin thread's PR, not this one.

## Code map locations

| Where | What |
|---|---|
| [brain/src/agent/MAP.md](../../brain/src/agent/MAP.md), "Node behaviour worth knowing" | The deliberate difference: chat memory, and History trimming. |
| `brain/src/agent/flow.rs` `Turn::fit_memory`, `SET_ASIDE`, `Driver::trimmed` | Fitting each request to the memory; the cut kept for the turn. |
| `brain/src/agent/chats.rs` `Fit`, `tokens`, `cut_point`, `trim_chunked`, `save_turn` | The chunked trim at save, and the older file. |
| `brain/src/agent/live.rs` `Desk::run_job`, `Desk::save`, `Live::trimmed` | The memory size used at save, and the turn's cut passed to it. |
| `brain/src/agent/mod.rs` `stop_plainly` | A plain stop message, without "not ported yet". |
| [brain/tests/MAP.md](../../brain/tests/MAP.md): `prompts.rs`, `live.rs` (`CHUNK_TRIM`) | The tests. |

## Failed so far

Nothing.
