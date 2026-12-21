# Handoff: Lightsmith on the Rust brain alone (slices 17 and 18)

Owner's call (Dec 14, again Dec 21): Lightsmith runs on the Rust brain only, with no Node brain behind it. Slice 17
switches the app over; slice 18 takes Node out of the kit and the installer.

## Code map locations

- [CODEMAP.md](../../CODEMAP.md) "Front door": `core/src/main.rs` (`--brain none`, `--window`), `core/src/starter.rs`,
  `core/src/routes.rs` `not_here`, `core/src/proxy.rs` and `relay.rs` (a Node brain behind bob-core: tests only).
- [app/MAP.md](../../app/MAP.md): `src/host.rs` `start`, `handle` (`restart` reopens the app), `src/main.rs` `on_exit`.
- [brain/src/MAP.md](../../brain/src/MAP.md): `home_find.rs`, `shell/window.rs` (`attach_stdout`, the one window line).
- `.github/workflows/kit.yml` "Assemble": what the kit holds.

## Where it stands

Slice 17 (switch-over):

- `bob-core --window`: the window's whole brain. Every route group in Rust, no Node. Before it listens it finds the
  home folder as Bob's Node starter did (Bob's app/light/start-core.mjs, electron/home-json.cjs, home-setup.cjs):
  home.json beside the program, then appData/Bob/home.json, a home above the program, BOB_AGENT_DIR, the old default
  folder. A move left by Settings is finished first. On a fresh computer it asks where the home goes (suggested: a
  "Lightsmith" folder in your own folder), notes the answer in home.json, and writes a starting config.json. It takes
  config.json's port, says `starting` and `ready` on its tagged stdout line, and stops the engines it started when the
  window goes (stdin ends).
- One window line: `starter.rs` `Bridge` writes through the brain's own `shell::window` line (`attach_stdout`) and is
  the only reader of stdin, passing every answer to it. So the first-run questions and the routes that ask the window
  something (front, restart, quit, pickers) share one id count. `{"do":"restart"}` (the Restart button after a freeze)
  closes the window, stops the brain and opens the app again with the same arguments.
- A request no Rust route answers gets 501 `{"error": "Not in Lightsmith yet: METHOD /path"}`. With a passcode lock or
  people's profiles on, every such request gets a plain 503 that says so instead of an open door.

Slice 18 (Node out):

- The window starts only bob-core `--window`. The Node path (`start_node`, `node_for`, `app_root`, the front door in
  front of Node, `core_args`, `phone_access_on`, `LIGHTSMITH_NODE`, `LIGHTSMITH_CORE`) is gone.
- The kit no longer downloads Node or carries Bob's brain (electron/, src/, light/). It carries the programs plus the
  Bob helper files the Rust brain runs with Python, beside the program where `Machine::app_dir` points: audio/
  (bob-voice.py, bob-audio.py), model3d/, public/voice-samples/, src/office-uno.py, with LICENSE-Bob and
  BOB-COMMIT.txt. `bob_ref` defaults to Bob's main.
- bob-core keeps `--brain PORT` (proxy.rs, relay.rs): the parity tests and core/tests start a Node brain behind it.
  The app never does.
- Node is still used, only when the computer has it on the PATH (or BOB_NODE): the Forge's run scripts
  (lab_steps.rs `node_program`), run_code's JavaScript (agent/run_code.rs, says "Node.js isn't installed" otherwise)
  and MCP apps that are Node scripts. Made tools and tool packs run in QuickJS (PR 159).

Tested: `cargo test -p bob-core` (tests/rust_only.rs: 501 by name, a Rust route answers, the window mode finds the home
from home.json and says its port, ends with its window, asks on a fresh computer and writes home.json and config.json;
the bridge's question and answer by id), `cargo test -p lightsmith`, brain, ui and page-chat tests. Not yet checked in
the app.

Window calls with no Rust route on Dec 21 after the stack (PR 165), answered 501:
- /api/health GET and POST (the Health panel's checks and fixes)
- /api/phone-access, /api/phone-access/firewall (linked devices: bob-core listens on this computer only)
- /api/lab/best/parts, plan, start, use (waits on Teach it, slice 13)
- /api/adventure/*, /api/games/* (slice 16, not started)

## Next steps

1. Port /api/health (Bob's health.js checks and fixes) and phone access (a door for linked devices in bob-core).
2. Check in the app on a real computer: first run (the question), an existing Bob home, chat with a local model,
   the Restart button.
3. The Windows installer (PR 62) ships the kit as it is now: no Node.

## What failed

Nothing yet.
