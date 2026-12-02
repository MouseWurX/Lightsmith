# Porting Bob's brain to Rust

Bob's brain program (MouseWurX/Bob, `app/src`, about 83K lines of Node) moves into `lightsmith-brain` one route group
at a time. bob-core stays the front door: `--rust history,chats` (or `BOB_CORE_RUST`) answers those groups in Rust,
and everything else still goes to Node. Off by default. Node leaves when every group is here.

## Rules

- A group is ported only with a parity test: `tests/parity.rs` starts Bob's real brain on one copy of a test home and
  this crate on another, sends the same calls (`tests/cases.json`) and compares status and JSON. Without a Bob
  checkout the answers recorded in `tests/golden/` stand in for Node. Record again after changing a case:
  `BOB_APP=<bob>/app LIGHTSMITH_RECORD=1 cargo test --release -p lightsmith-brain --test parity`.
- Keep Bob's behaviour and its tested defaults. Lamplight carries over unchanged.
- Brain calls: a connect timeout only, never a whole-request timeout; check `/health` before calling a server lost;
  keep the prompt prefix byte-identical to Node's so the server's cache works.
- Thinking is on only for plan and review steps. Higher Effort means more workflow, never more thinking. No thinking
  budgets.
- Rust answers only while the home has no passcode lock and no people's profiles (`Brain::may_answer`).
- Handlers never read the real computer in tests: homes live under `tests/homes/`, environment keys are passed in.

## While Node still runs

Node keeps its own copy of settings and chats in memory. So, until Node is gone:

- Routes that only read files can be switched on at once (Rust reads the files fresh on each call).
- Routes that write, or that report what Node is running (the engine, the queue), stay Node's. Their Rust ports are
  built and parity-tested now, and switch on together when Node leaves (the "cut-over" groups below).

### Chats while Node runs

Node keeps each chat it has opened in memory (brain-chats.js session) and writes `sessions/<id>.json` when a turn
ends (saveSession, in the turn's finally). Your message goes into memory as the turn starts, and Bob's replies and tool
steps as they come; none of it reaches the file until the turn is over. So /api/history read from the file is behind
Node's by the whole running turn (seconds for a quick answer, as long as the job for a long one), and then catches up
at once. Node also never re-reads a chat it holds: a chat file written by another path while Node holds that chat
(a phone carrying the same `phone-...` chat again, or a chat brought in under an id that was opened while empty) shows
in Rust at once and in Node only after a restart. Guest chats are never written, so only Node shows them.
/api/chats, /api/topics, /api/search and /api/pins read the files in Node too, so they match Node while it runs.

Writes that stay Node's until the cut-over: POST /api/msg/edit and /api/msg/delete (msg-menu.js), turn undo
(turn-changes.js), /api/chat/compact, /api/chat/redo, /api/chat/clear, fading in delete mode, the Topics changes
(/api/topics/*, /api/hk/*, /api/pin), /api/pins POST, and chat export (/api/chats/save, a file download, not JSON).

## Order and state

| Step | Group | Routes | State |
|---|---|---|---|
| 1 | history | GET /api/history | ported, parity-tested (cut-over: Node answers from memory, the file lags a running turn) |
| 1 | chats | GET /api/chats, /api/topics, /api/topics/messages, /api/search, /api/pins | ported, parity-tested (can switch on now: Node reads these from the files too) |
| 1 | settings | GET /api/settings | in progress (runtime fields: cut-over) |
| 1 | status | GET /api/status, /api/brain | in progress (cut-over: reports the engine) |
| 2 | engine | Lamplight start/stop, health, model load | in progress (cut-over) |
| 3 | agent | POST /api/chat: the agent loop, tools, Effort workflows | prompt assembly in progress (cut-over) |
| 4 | the rest | Lab, setup, catalog, hands, voice, pictures, Bob-Net, ... | not started |
