# Handoff: chat and memory write routes (slice 9)

Slice 9 of the Node-out plan: the chat, memory and kit write routes Bob's Node brain answered, ported to the Rust
brain so Node can leave.

## Where in the code map

- [brain/src/MAP.md](../../brain/src/MAP.md), "Chat and memory writes": `brain/src/chat_memory/` (mod.rs, chats.rs,
  memory.rs, kit.rs, tests.rs).
- `brain/src/lib.rs` `ROUTES`, the rows under "Slice 9"; `Call.file_name` (the `x-file-name` header, read in
  `core/src/routes.rs`).
- `brain/src/agent/live.rs` `Desk::working_now`, `Desk::forget_mem_projects` (Amnesia).
- [brain/PORT.md](../../brain/PORT.md): rows kit-writes, memory-writes, chat-writes: more, memory: more.
- Tests: `brain/tests/cases.json` home `chat-memory`, `brain/tests/homes/chat-memory/`,
  `brain/tests/golden/chat-memory.json` (recorded from Bob 4ac3ae6).

## Routes

| Group | Routes |
|---|---|
| chat-writes | POST /api/chat/try, /api/chat/save-test, /api/chats/share, /api/chats/look, /api/chats/bring-in; GET /api/fade; GET+POST /api/amnesia |
| memory-writes | POST /api/memory/text, /api/memory/forget, /api/memory/recall, /api/digest/now; GET /api/memory/sources |
| kit-writes | POST /api/prompts, /api/refs, /api/refs/upright, /api/refs/update, /api/refs/delete, /api/own-kit/{delete,restore,purge} |

All are cut-over groups: Node holds chats, the made list and amnesia state in memory, so they switch on when Node
leaves (slice 17/18).

## Where it stands

- Ported and tested: 52 calls on the chat-memory home compared with Node 4ac3ae6 by answer and the files they change
  (`cargo test --release -p lightsmith-brain --test parity`); 6 unit tests in `chat_memory/tests.rs` for Try from here,
  Save as test, Look and Bring in (ChatGPT export and Markdown), the digest and Forget.
- Not yet checked in the app.

## Deliberate differences from Bob

- Recall (POST /api/memory/recall) matches topics by words only (no vectors) and keeps no
  sticky project between calls.
- The digest lists same-day chats in file order.
- Share takes the computer name from COMPUTERNAME or HOSTNAME.
- Save as test does not refuse questions that are chat lessons (Bob main added that after 4ac3ae6).
- GET /api/look (Bob main only, not in 4ac3ae6) is not ported.
- Prompts' file picker always answers "type the file instead" (canPick false): Bob's picker was Electron's.
- With the memory vault on, POST /api/memory/text answers 401, as Node does while locked.
- Settings checks kept as in Bob (tryFromHere, chatFiles, amnesiaOffer, memoryRecall, promptMenu). Their defaults are
  the config and default-on work's call (docs/default-on.md), not this slice's. None of the limits in
  the unhobble rules list (no-hobbles) come back.

## Not tested by parity

New ids and times: Try from here, Save as test, Bring in, the digest, adding a reference, adding prompts and starters.
The first four have unit tests; adding a reference and new prompt ids don't yet.

## Next step

Switch these groups on with the cut-over (slice 17), then a person checks Amnesia, Share, Bring in and the reference
shelf in the running app.
