# Plugins: code map

The Plugins page (`lightsmith-page-plugins`): the catalog, install, update and remove, and the views that installed
plugins put in the rail. Plugins carry data and settings only; every view is drawn by this crate. The plugin catalog
itself lives in `catalog/` and is mirrored to MouseWurX/lightsmith-plugins.

## Files

| File | What it holds |
|---|---|
| `src/lib.rs` | `PluginsPage` (the `Page` impl): installed list, catalog check, install/remove in the background, adds and removes rail pages; `words` for Find anything. |
| `src/store.rs` | Where plugins live (`<home>/plugins/<id>`), catalog download, staged install checked by size and sha256, update with rollback, remove. |
| `src/spec.rs` | `PageSpec`: one plugin page file (`id`, `title`, `icon`, `view`, `data`), checked and read. |
| `../../core/src/plugins.rs` | Included as `rules`: the plugin.json manifest and catalog rules, shared with the front door. |
| `src/tests.rs` | Install, update, remove against fakes; the shipped catalog matches its files. |
| `src/bin/make-catalog.rs` | Writes `catalog/catalog.json` from the plugin folders (`ORDER` lists them). |
| `tools/sc-knowledge.py` | Writes TACCO's ship facts (`catalog/star-citizen/knowledge/ships.jsonl`) from the Star Citizen Wiki API; run after each game patch. Read by the brain's lookup (`brain/src/knowledge.rs`). |
| `tools/alt-codes-characters.py` | Writes Alt Codes' character list (`catalog/alt-codes/pages/alt-codes.json`) from the Unicode database. |
| `src/views/mod.rs` | `KNOWN` views and `make`: which view a page file's `view` names. |
| `src/views/kit.rs` | Drawing helpers for Adventure, Journey and Everyday; `plain` keeps emoji out of brain text. |
| `src/views/games.rs`, `games_state.rs` | Games (view `games`): drawing, and the state and move fields tested without a window. |
| `src/views/adventure.rs` | Adventure (view `adventure`): the brain's game-master state. |
| `src/views/journey.rs` | Journey (view `journey`): save, trophies, land preview. |
| `src/views/copilot.rs` | TACCO, the Star Citizen co-pilot (view `sc-copilot`): the page (Read the game, callouts, replay, readings, log, user.cfg), settings in plugin-data. |
| `src/views/copilot/feed.rs` | `Telemetry` (readings), `Frame`, `Replay` of JSON-lines recordings, `to_line` for recording. |
| `src/views/copilot/callouts.rs` | Rule engine: hysteresis, cooldown, quiet start, de-duplication; built-in `DEFAULTS` rules. |
| `src/views/copilot/speak.rs` | Numbers and units as words. |
| `src/views/copilot/user_cfg.rs` | Adding and undoing the telemetry lines in the game's user.cfg, per channel folder. |
| `src/views/copilot/live/mod.rs` | The live loop: discover, stream, decode, callouts, record, reconnect with backoff. `Link` states for the page. |
| `src/views/copilot/live/discover.rs` | The server address from the newest Game.log (LIVE, PTU, ...); local addresses only. |
| `src/views/copilot/live/client.rs` | gRPC over plain HTTP/2 (h2 on a one-thread tokio): `stream`, `Framer`; a fake game server in its tests. |
| `src/views/copilot/live/pb.rs` | Minimal protobuf wire reader (and a writer for tests). |
| `src/views/copilot/live/decode.rs` | `TelemetryStreamResponse` to `Telemetry` (field numbers, units, proto3 zeros); ship `Names` from page data. |
| `src/views/altcodes.rs` | Alt Codes (view `alt-codes`): search and copy characters; the "Type by code anywhere" switch, kept in plugin-data. |
| `src/views/altcodes/capture.rs` | The type-by-code decisions (tap Right Ctrl, hex, Enter), no system calls, fully tested. |
| `src/views/altcodes/win.rs` | Windows only: low-level keyboard and mouse hook thread and `SendInput`. |
| `src/views/everyday.rs` | Everyday (view `everyday`): the today card, focus timer, receipt tracker and Sunday digest cards; Save as CSV; the local clock offset for the today card's times. |
| `src/views/everyday_state.rs` | Everyday's calls (`Req`), replies, and words (dates, times, money, weather), tested without a window. |

## Everyday

Four cards, each with its own switch (the settings keys `todayCard`, `focusTimer`, `receipts`, `weeklyDigest`, shared
with Settings, Tools). `State::first_show` reads `/api/settings` and `/api/everyday/{today,focus,spending}` the first
time the page is drawn; every call is a `Req` the view runs through `Ctx::spawn`. Writes: `POST /api/settings`,
`/api/everyday/focus`, `/api/everyday/spending` (remove a line), `/api/digest/now`. Save as CSV fetches
`/api/everyday/spending.csv` straight from the brain (`fetch_csv`) to a path from the save dialog. The `focus-done`
event ends the timer. Focus lengths come from the page file's `data.focusMinutes`. Everyday keeps no plugin-data.

## Data kept outside the plugin folder

`<home>/plugin-data/<id>/` survives plugin updates: TACCO's `settings.json` and `recordings/session-NNN.jsonl`,
Alt Codes' `settings.json`. Removing a plugin leaves it.

## Knowledge files

A plugin may ship fact files (plugin.json `knowledge`, JSON lines, under `knowledge/`). The Plugins page installs them
like any file; only the brain reads them (`brain/src/knowledge.rs`). TACCO ships `knowledge/ships.jsonl`. An app
older than this key refuses the manifest, so mirror such a plugin to MouseWurX/lightsmith-plugins only after a
release that reads it.

## Catalog

`catalog/<id>/plugin.json` and `pages/*.json` per plugin; run `lightsmith-make-catalog` after any change, then mirror
the folder to MouseWurX/lightsmith-plugins.
