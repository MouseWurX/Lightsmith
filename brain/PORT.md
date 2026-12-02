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

## Order and state

| Step | Group | Routes | State |
|---|---|---|---|
| 1 | history | GET /api/history | in progress |
| 1 | chats | GET /api/chats, /api/topics, /api/search | in progress |
| 1 | settings | GET /api/settings | in progress (runtime fields: cut-over) |
| 1 | status | GET /api/status, /api/brain | cut-over: parity on idle homes (fresh, status-coding, status-gaming); Ollama asked live, picture engine and queue as never started |
| 2 | engine | Lamplight start/stop, health, model load | cut-over: command line and Lamplight keys match Node on 16 starts and 6 engine picks (tests/engine_args.rs), start/health/stop/crash restart against a fake server (tests/engine_life.rs); beside role, shared graphics, step fit, hot experts and Bob-Net spread not yet ported |
| 3 | agent | POST /api/chat: the agent loop, tools, Effort workflows | prompt assembly in progress (cut-over) |
| 4 | the rest | Lab, setup, catalog, hands, voice, pictures, Bob-Net, ... | not started |
