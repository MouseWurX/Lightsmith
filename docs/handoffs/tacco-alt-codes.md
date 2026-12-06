# Handoff: TACCO (Star Citizen) and Alt Codes plugins

Branch `claude/project-thread-kl6ktq`, pull request #34. Code map: [pages/plugins/MAP.md](../../pages/plugins/MAP.md).

## Code map locations

- [pages/plugins/MAP.md](../../pages/plugins/MAP.md), rows for `src/views/copilot.rs` and `src/views/copilot/` (feed,
  callouts, user_cfg, `live/` discover, client, pb, decode) for TACCO.
- Same map, rows for `src/views/altcodes.rs`, `src/views/altcodes/capture.rs` and `src/views/altcodes/win.rs`, plus
  `tools/alt-codes-characters.py`, for Alt Codes.
- Same map, "Data kept outside the plugin folder" (`<home>/plugin-data/<id>/`) and "Catalog".
- [core/src/plugins.rs](../../core/src/plugins.rs) for the manifest rules (where the GUPPI `games` key lands).

## Where it stands (2026-12-06)

- TACCO 0.3.0: reads the live game (Game.log discovery, gRPC stream, own protobuf decoder), reconnects across game
  restarts, records sessions for replay, user.cfg setting names corrected and applied to every channel folder.
- Alt Codes 1.0.0: search and copy 1,201 characters; on Windows, type any character anywhere (tap Right Ctrl, hex,
  Enter). Replaces Bob's Dec 4 tray app, without its problems (key logging, blocked Right Ctrl, stray Backspaces).
- Tested: `cargo test --release -p lightsmith-page-plugins` passes on Linux (99 tests), including a fake game server
  streaming over real HTTP/2. The Windows hook compiled with `cargo check --target x86_64-pc-windows-gnu`; CI builds
  and tests on Windows, Mac and Linux once the PR is ready.
- **Not yet checked in the app.** TACCO needs Star Citizen running with telemetry on (the layout comes from the
  sc-telemetry project's notes, tested by them on PTU 5.0.0 only). Alt Codes needs typing in real Windows programs.

## Next step

1. Merge #34 once CI passes.
2. GUPPI's PR #31 adds the `games` manifest key. Whichever merges second merges main, adds
   `"games": ["StarCitizen.exe"]` to `catalog/star-citizen/plugin.json` and reruns `lightsmith-make-catalog`.
3. When #31 and #34 are both merged, copy `pages/plugins/catalog/` to MouseWurX/lightsmith-plugins (README table too)
   and close that repo's PR #1, which it replaces.
4. A person checks both plugins in the running app.

## Possible follow-ups

- Speak callouts aloud (the brain's `POST /api/speak`); today they go to the log.
- TACCO: events (downed), per-face shields once a ship with several faces is recorded, more ship names in page data.
- Alt Codes: pause typing by code while a game runs (GUPPI's Gaming mode knows).

## What failed along the way

- The first callout rule used priority 10; the engine caps priorities at 9.
