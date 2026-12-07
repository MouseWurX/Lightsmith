# Architecture

Why Lightsmith is built the way it is, and what must not break. For where code lives, see the crate table in
[README.md](README.md); for the decisions behind this, see [docs/decisions.md](docs/decisions.md).

## The shape

    window (app/ + pages/* + ui/)  ->  front door (core/, bob-core)  ->  brain (brain/ in Rust, or Bob's Node brain)
                                                                              |
                                                                              v
                                                                  engine: Lamplight (llama-server)

- **Window.** Native Rust, drawn on the CPU with no web engine, so the graphics card's memory stays with the model.
  Pages plug in through `shell/` (the `Page` trait); a page never talks to the engine.
- **Front door** (`core/`). The only part that speaks HTTP to the window. It sends each route group either to the
  Rust brain or, while the port is unfinished, to Bob's Node brain.
- **Brain** (`brain/`). Bob's brain moved to Rust one route group at a time. Handlers are plain functions of
  `(Brain, Call) -> Reply`, with no sockets, so they test without a server. The plan and status are in
  [brain/PORT.md](brain/PORT.md).
- **Engine.** Lamplight, our llama.cpp-based `llama-server`, in its own repository
  ([MouseWurX/lamplight](https://github.com/MouseWurX/lamplight)).

## Invariants

1. **Parity before switching.** A route group answers from Rust only once `brain/tests/parity.rs` shows its answers
   equal Bob's Node brain on the same home. Recorded answers live in `brain/tests/golden/`.
2. **One engine launcher.** Only `brain/src/engine/` (`server.rs`) starts, waits for, stops or restarts Lamplight,
   and only after the cut-over from Node. No other module spawns the engine.
3. **Engine changes go to Lamplight.** Lightsmith never patches or wraps engine behaviour it could fix at the
   source; flags and environment keys carry over unchanged.
4. **Same home as Bob.** Lightsmith reads Bob's home folder in place (`brain/src/home.rs`: `BOB_CONFIG`,
   `BOB_AGENT_DIR`), so chats and settings need no copy. See [docs/migrating-from-bob.md](docs/migrating-from-bob.md).
5. **Model calls:** connect time limit only, `/health` before calling a server lost, prompt prefix byte-identical so
   the engine's cache works.
6. **Off by default.** New behaviour waits behind a setting, flag or environment key until a test shows a gain.
7. **Tests never read the real computer.** Homes live under `brain/tests/homes/`; environment keys are passed in.

## Review-required areas

Changes here need the owner's review even when tests pass, because a confident mistake does quiet damage:

- **The Lab** (`brain/src/lab*.rs`, `brain/src/forge.rs`, `pages/lab/`): making, cutting, merging and healing models.
  Since Dec 7, 2026 (owner's rule) a Lab change that works and that a person can use easily doesn't wait on his
  review; anything in the Lab that spends money still falls under the money rule below. Planned: golden tests that run
  the same recipe on a tiny test model and compare the output file's checksum.
- **The engine launcher** (`brain/src/engine/`).
- **Anything that spends money or rents machines** (`brain/src/rent.rs`).
- **Release workflows** (`.github/workflows/`) and [RELEASES.md](RELEASES.md).
