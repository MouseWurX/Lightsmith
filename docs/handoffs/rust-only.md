# Handoff: Lightsmith on the Rust brain alone (slices 17 and 18)

Owner's call (Dec 14, again Dec 21): Lightsmith runs on the Rust brain only, with no Node brain behind it. Slice 17
switches the app over; slice 18 takes Node out of the kit and the installer.

## Code map locations

- [CODEMAP.md](../../CODEMAP.md) "Front door": `core/src/main.rs` (`--brain none`, `--window`), `core/src/starter.rs`,
  `core/src/routes.rs` `not_here`, `core/src/proxy.rs` (Node path only).
- [app/MAP.md](../../app/MAP.md): `src/host.rs` `start` (Rust alone), `start_node` (LIGHTSMITH_NODE=1).
- [brain/src/MAP.md](../../brain/src/MAP.md): `home_find.rs`.

## Where it stands (slice 17)

- `bob-core --window`: the window's whole brain. Every route group in Rust, no Node. Before it listens it finds the
  home folder as Bob's Node starter did (Bob's app/light/start-core.mjs, electron/home-json.cjs, home-setup.cjs):
  home.json beside the program, then appData/Bob/home.json, a home above the program, BOB_AGENT_DIR, the old default
  folder. A move left by Settings is finished first. On a fresh computer it asks where the home goes (suggested: a
  "Lightsmith" folder in your own folder), notes the answer in home.json, and writes a starting config.json. It takes
  config.json's port, says `starting` and `ready` on its tagged stdout line, and stops the engines it started when the
  window goes (stdin ends).
- A request no Rust route answers gets 501 `{"error": "Not in Lightsmith yet: METHOD /path"}`. With a passcode lock or
  people's profiles on (Node's door, slice 5), every such request gets a plain 503 that says so instead of an open
  door.
- `app/src/host.rs` starts only bob-core `--window`. `LIGHTSMITH_NODE=1` keeps the old Node path until slice 18.
  Linked device access (phones) needs Node's door; it isn't served in Rust-only mode yet (slice 5).
- kit.yml sets `LIGHTSMITH_COMMIT` for the update check (slice 11, PR 158).

Tested: `cargo test -p bob-core` (tests/rust_only.rs: 501 by name, a Rust route answers, the window mode finds the home
from home.json and says its port, ends with its window, asks on a fresh computer and writes home.json and config.json;
parse tests), `cargo test -p lightsmith-brain --lib home_find`, `cargo test -p lightsmith`. Not yet checked in the app.

Window calls still answered 501 on the day of the switch: /mnt/project-files/rust-only/window-calls-missing.md in the
project's shared files lists them, each with the slice that owns it.

## Next steps

1. When PR 158 (app shell, slice 11) is on main: its `lightsmith_brain::shell::window` line and `starter.rs`'s
   `Bridge` both read stdin; keep one (feed the shell line from the bridge's reader, or the other way round), and make
   host.rs start the app again on `{"do":"restart"}` (today it quits).
2. Slice 18, after PR 159 (Maker, tool packs and repository jobs on QuickJS) merges: drop Node from kit.yml (the Node
   download and Bob's app files under brain/), `start_node`, `node_for`, `app_root`, `front`, `core_args`, proxy.rs and
   relay.rs, and the installer's Node.
3. Check in the app on a real computer: first run (the question), an existing Bob home, chat with a local model.

## What failed

Nothing yet.
