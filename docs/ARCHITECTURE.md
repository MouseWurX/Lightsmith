# Architecture

Why Lightsmith is built the way it is, and what must not break. For where code lives, see the crate table in
[README.md](../README.md); for the decisions behind this, see [docs/decisions.md](decisions.md).

## The shape

    window (app/ + crates/pages/* + crates/ui/)  ->  front door (crates/core/, bob-core)  ->  brain (crates/brain/ in Rust, or Bob's Node brain)
                                                                              |
                                                                              v
                                                                  engine: Lamplight (llama-server)

- **Window.** Native Rust, drawn on the CPU with no web engine, so the graphics card's memory stays with the model.
  Pages plug in through `crates/shell/` (the `Page` trait); a page never talks to the engine.
- **Front door** (`crates/core/`). The only part that speaks HTTP to the window. It sends each route group either to the
  Rust brain or, while the port is unfinished, to Bob's Node brain.
- **Brain** (`crates/brain/`). Bob's brain moved to Rust one route group at a time. Handlers are plain functions of
  `(Brain, Call) -> Reply`, with no sockets, so they test without a server. The plan and status are in
  [crates/brain/PORT.md](../crates/brain/PORT.md).
- **Engine.** Lamplight, our llama.cpp-based `llama-server`, in its own repository
  ([MouseWurX/lamplight](https://github.com/MouseWurX/lamplight)).

## Invariants

1. **Parity before switching.** A route group answers from Rust only once `crates/brain/tests/parity.rs` shows its answers
   equal Bob's Node brain on the same home. Recorded answers live in `crates/brain/tests/golden/`.
2. **One engine launcher.** Only `crates/brain/src/engine/` (`server.rs`) starts, waits for, stops or restarts Lamplight,
   and only after the cut-over from Node. No other module spawns the engine.
3. **Engine changes go to Lamplight.** Lightsmith never patches or wraps engine behaviour it could fix at the
   source; flags and environment keys carry over unchanged.
4. **Same home as Bob.** Lightsmith reads Bob's home folder in place (`crates/brain/src/home.rs`: `BOB_CONFIG`,
   `BOB_AGENT_DIR`), so chats and settings need no copy. See [docs/migrating-from-bob.md](migrating-from-bob.md).
5. **Model calls:** connect time limit only, `/health` before calling a server lost, prompt prefix byte-identical so
   the engine's cache works.
6. **On once it works.** A working feature is on by default and tested that way. Off only while it waits on a real
   speed or quality result, or when it spends money or sends data out; [docs/default-on.md](default-on.md) lists each.
7. **Tests never read the real computer.** Homes live under `crates/brain/tests/homes/`; environment keys are passed in.

## Review-required areas

The Lab (`brain/src/lab*.rs`, `crates/brain/src/forge.rs`, `crates/pages/lab/`) is not one of them: Lab changes merge when they work
and a person can use them easily in the app (owner, 7 Dec 2026). Planned: golden tests that run the same recipe on a
tiny test model and compare the output file's checksum.

Changes here need the owner's review even when tests pass, because a confident mistake does quiet damage:

- **The engine launcher** (`crates/brain/src/engine/`).
- **Anything that spends money or rents machines** (`crates/brain/src/rent.rs`).
- **Release workflows** (`.github/workflows/`) and [docs/RELEASES.md](RELEASES.md).
