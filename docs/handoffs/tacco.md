# Handoff: TACCO (Star Citizen plugin)

Branch `claude/project-thread-kl6ktq`. Pull requests: #34 (live reader, merged), the speech and landing PR (open). Code map: [pages/plugins/MAP.md](../../pages/plugins/MAP.md).

## Code map locations

- [pages/plugins/MAP.md](../../pages/plugins/MAP.md), rows for `src/views/copilot.rs` and `src/views/copilot/` (feed,
  callouts, voice, user_cfg, `live/` discover, gamelog, client, pb, decode).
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

## Speech and landing (2026-12-07, open PR)

- Callouts are spoken (Callouts switch, now saved in settings.json, off by default) in the voice set up in Settings,
  Voice, from the reading thread itself, so they are heard while the game has the screen. A short queue: urgent
  lines (priority 8 and 9) cut in, lines older than 6 seconds are dropped. A voice that fails shows why on the card.
- New readings from the stream: altitude (6), radar altitude (7), vertical speed (8), heading (10).
- New rules: gear still down after take-off (gear down, above 40 m, faster than 30 m/s; four lines in turn, again
  every 30 s), sink rate (below 200 m above ground, descending faster than 12 m/s), entering and leaving armistice,
  comms in and out of range (from Game.log, `live/gamelog.rs`).
- Rules can now give `say` as a list (taken in turn) and `repeat` (seconds) for reminders.
- Unproven in our lab, as we have yet to test: the sign of vertical speed (we assume negative is down), the
  thresholds, and the Game.log wording (from voidput/sc-telemetry's catalog, MIT, PTU 5.0).
- Tested: `cargo test --release -p lightsmith-page-plugins` with a fake voice and a written Game.log.

## The owner's plan for what comes after (the owner, 2026-12-07)

Voice commands next: switch NAV, SCM, mining, salvage and scanning modes, engage quantum, gear, lights and power
through the game's own actions (needs `server.game.telemetry.trigger.actions.enabled = 1`); the speed limiter by
keypresses ("Set speed 150", "Limiter quarter" = 25 %, saying "increasing velocity" or "decreasing velocity"); macros
you set up; wiggle (stay in the game while away) and auto-run, both off by default, with no warning text (the owner: "a
steel ball bearing on my W key" does the same; VoiceAttack is allowed).

## Next step

1. GUPPI's PR #31 adds the `games` key and bumps TACCO to 0.3.1; the plugins repo's PR #1 mirrors it after #31.
2. A person checks TACCO in the running app.

## Possible follow-ups

- Events (downed), per-face shields once a ship with several faces is recorded, more ship names in page data.

## What failed along the way

- The first callout rule used priority 10; the engine caps priorities at 9.
