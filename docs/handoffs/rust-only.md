# Handoff: Lightsmith on the Rust brain alone (slices 17 and 18)

Owner's call (Dec 14, again Dec 21): Lightsmith runs on the Rust brain only, with no Node brain behind it. Slice 17
switches the app over; slice 18 takes Node out of the kit and the installer.

## Code map locations

- [CODEMAP.md](../../CODEMAP.md) "Front door": `crates/core/src/main.rs` (`--brain none`, `--window`), `crates/core/src/starter.rs`,
  `crates/core/src/routes.rs` `not_here`, `crates/core/src/proxy.rs` and `relay.rs` (a Node brain behind bob-core: tests only).
- [crates/app/MAP.md](../../crates/app/MAP.md): `src/host.rs` `start`, `handle` (`restart` reopens the app), `src/main.rs` `on_exit`.
- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `home_find.rs`, `shell/window.rs` (`attach_stdout`, the one window line).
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
- bob-core keeps `--brain PORT` (proxy.rs, relay.rs): the parity tests and crates/core/tests start a Node brain behind it.
  The app never does.
- Node is still used, only when the computer has it on the PATH (or BOB_NODE): the Forge's run scripts
  (lab_steps.rs `node_program`), run_code's JavaScript (agent/run_code.rs, says "Node.js isn't installed" otherwise)
  and MCP apps that are Node scripts. Made tools and tool packs run in QuickJS (PR 159).

Tested: `cargo test -p bob-core` (tests/rust_only.rs: 501 by name, a Rust route answers, the window mode finds the home
from home.json and says its port, ends with its window, asks on a fresh computer and writes home.json and config.json;
the bridge's question and answer by id), `cargo test -p lightsmith`, brain, ui and page-chat tests. Not yet checked in
the app.

Health and phone access (after PR 171):

- GET and POST /api/health (`crates/brain/src/health.rs`, group harness): engine, model, graphics memory (nvidia-smi), disk
  space, Mesh devices (each paired address takes a connection within 2.5 s), the last 5 errors in the log, crash
  reports. Fixes: load the chat model now, unload models (not while a job runs). A fix that opens a place names a
  Settings section (`go:section:models`, `data`, `devices`) or action (`go:action.helpBundle`); the Settings page
  follows both (crates/pages/settings panel_drain). Left out: Bob's weekly reliability line and per-tool error counts (the Rust
  brain keeps no such counters yet).
- GET and POST /api/phone-access, POST /api/phone-access/firewall (`crates/brain/src/phone.rs`, group safety): the same
  config.json "remote" keys as Bob, the passcode locked with Locked secrets, a new 8-digit passcode shown once, the
  Windows rule "Lightsmith (Tailscale only)" added as administrator on a click (Windows asks), the line to run for ufw
  or firewalld on Linux.
- bob-core's door (`crates/core/src/door.rs`): while phone access is on with a passcode, it listens on this computer's
  Tailscale addresses and, unless Home network access is off, its home addresses, looks again every minute and right
  after a settings change. A caller needs an allowed address (Tailscale, or this home network), a Host the door answers
  to, and the passcode's cookie, which POST /login sets (5 tries a minute; the cookie is Bob's, so Bob's Mesh peers
  that log in get the same one). Requests through the door are never local.

Tested: unit tests for the checks, the patch rules, netsh and ufw reading, the admin script, the door's admit rules
and sign-in limit. Not yet checked in the app or with a real phone; the Windows firewall prompt and Tailscale need a
real computer (unproven in our lab, as we have yet to test).

Window calls still answered 501:
- /api/lab/best/parts, plan, start, use (waits on Teach it, slice 13)
- /api/adventure/*, /api/games/* (slice 16, not started)
- The calls other devices make to this one over the Mesh (/api/lend/hello and the rest of Bob's share-brains door,
  /api/pair/*) are not in Rust yet, so a paired Bob reaches the door but its Mesh calls get 501.

## Next steps

1. Port the Mesh calls other devices make (/api/lend/*, /api/pair/*), and the outgoing hello, so Health's Mesh line
   can say which devices are willing, not only reachable.
2. Check in the app on a real computer: first run (the question), an existing Bob home, chat with a local model,
   the Restart button, the Health panel, Pair a phone with Tailscale.
3. The Windows installer (PR 62) ships the kit as it is now: no Node.

## What failed

Nothing yet.
