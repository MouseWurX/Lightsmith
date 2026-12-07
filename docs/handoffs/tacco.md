# Handoff: TACCO (Star Citizen plugin)

Branch `claude/project-thread-kl6ktq`, pull request #34 (merged). Code map: [pages/plugins/MAP.md](../../pages/plugins/MAP.md).

## Code map locations

- [pages/plugins/MAP.md](../../pages/plugins/MAP.md), rows for `src/views/copilot.rs` and `src/views/copilot/` (feed,
  callouts, user_cfg, `live/` discover, client, pb, decode).
- Same map, "Data kept outside the plugin folder" (`<home>/plugin-data/<id>/`) and "Catalog".
- [core/src/plugins.rs](../../core/src/plugins.rs) for the manifest rules (where the GUPPI `games` key lands).

## Where it stands (2026-12-06)

- TACCO 0.3.0 (merged in #34, in the plugin catalog): reads the live game (Game.log discovery, gRPC stream, own
  protobuf decoder), reconnects across game restarts, records sessions for replay, user.cfg setting names corrected
  and applied to every channel folder.
- Tested: `cargo test --release -p lightsmith-page-plugins` on Linux, including a fake game server streaming over
  real HTTP/2; CI passed on Windows, Mac and Linux.
- **Not yet checked in the app.** Needs Star Citizen running with telemetry on (the layout comes from the
  sc-telemetry project's notes, tested by them on PTU 5.0.0 only).

## Next step

1. GUPPI's PR #31 adds the `games` key and bumps TACCO to 0.3.1; the plugins repo's PR #1 mirrors it after #31.
2. A person checks TACCO in the running app.

## Possible follow-ups

- Speak callouts aloud (the brain's `POST /api/speak`); today they go to the log.
- Events (downed), per-face shields once a ship with several faces is recorded, more ship names in page data.

## What failed along the way

- The first callout rule used priority 10; the engine caps priorities at 9.
