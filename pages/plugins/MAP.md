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
| `src/bin/sc-peek.rs` | `lightsmith-sc-peek`: walks you through situations in Star Citizen and writes which telemetry fields arrive in each (field paths, counts, number ranges, never text) and what TACCO reads. For checking a new patch. |
| `tools/sc-install/` | Reads ship stats from the player's own Star Citizen install, read-only (`sc_install_rows.py`, with `dcb_v8.py` for the game's DataCore v8 and scdatatools for Data.p4k), and `compare.py` checks them field by field against the wiki API; `sc_install_mining.py` reads mining records and rock signatures for the RS table; `sc_install_dump.py` copies the game-data records facts are built from (items, crafting, missions, mining, star map, shops) into gzipped JSON lines; `sc_install_facts.py` turns a dump into `knowledge/crafting.jsonl` and `knowledge/missions.jsonl`; `sc_install_items.py` refreshes `knowledge/items.jsonl` from a dump plus the wiki list (prices); `sc_install_locations.py` writes `knowledge/locations.jsonl` from the star map; `sc_install_armour.py` writes the personal armour lines appended to `knowledge/items.jsonl` (a plugin may list at most 8 knowledge files); `sc_install_enemies.py` writes `knowledge/enemies.jsonl`; `uex5.py` writes `knowledge/trade.jsonl` (commodity prices) and serves UEX prices to the others; `uex_prices.py` saves UEX shop prices (public API, three polite requests); `sc_install_places.py` reads object-container positions (places per planet and moon) for TACCO GPS into places.json; `sc_install_probe.py` surveys the game database (record types, folders, samples) to plan readers for items, crafting and missions. Windows, where the game runs. |
| `tools/sc-quiz/` | The weak-spot quiz: `make_quiz.py` writes `quiz.jsonl` (100 seeded questions from the ship facts, install-confirmed fields only); `run_quiz.py` asks a running model server each question alone and with the top 5 lookup facts, and scores both. Starts no engine. |
| `tools/sc-knowledge.py` | Writes TACCO's ship facts (`catalog/star-citizen/knowledge/ships.jsonl`) from the Star Citizen Wiki API; run after each game patch. `--save-rows` keeps the wiki's rows, `--merge` checks them against the install's rows (newer patch wins on crew, cargo, speeds and fuel; new ships added from the install). Every fact carries patch, source and date. Read by the brain's lookup (`brain/src/knowledge.rs`). |
| `src/views/mod.rs` | `KNOWN` views and `make`: which view a page file's `view` names. |
| `src/views/kit.rs` | Drawing helpers for Adventure, Journey and Everyday; `plain` keeps emoji out of brain text. |
| `src/views/games.rs`, `games_state.rs` | Games (view `games`): drawing, and the state and move fields tested without a window. |
| `src/views/adventure.rs` | Adventure (view `adventure`): the brain's game-master state. |
| `src/views/journey.rs` | Journey (view `journey`): save, trophies, land preview. |
| `src/views/copilot.rs` | TACCO, the Star Citizen co-pilot (view `sc-copilot`): the page (Read the game, callouts, voice commands, mining scan numbers, StarStrings game text, replay, readings, log, user.cfg), settings in plugin-data. |
| `src/views/gamemacros.rs` | Game Macros (view `game-macros`, plugin `game-macros`): your spoken macros, wiggle and auto-run, split out of TACCO; never reads a game or its telemetry. Reuses TACCO's `macros::Hands`, `listen::Listener` (scope `Macros`, `NoGame`) and `voice`. Settings in plugin-data/game-macros, macros imported from TACCO's once. |
| `src/views/copilot/feed.rs` | `Telemetry` (readings), `Frame`, `Replay` of JSON-lines recordings, `to_line` for recording. |
| `src/views/copilot/callouts.rs` | Rule engine: hysteresis, cooldown, quiet start, de-duplication, reminders (`repeat`), several lines taken in turn; built-in `DEFAULTS` rules (gear still down, sink rate, armistice, comms). |
| `src/views/copilot/listen.rs` | Voice commands: push-to-talk key, `/api/transcribe`, `act` (words to game action or keypress job, spoken reply); `Ears` and `Game` traits for fakes. |
| `src/views/copilot/command.rs` | Words to `Command`: number words to digits, the allowed game `ACTIONS` (never destructive ones), speed, limiter, target by name or next hostile/friendly/attacker (`Scope::Tacco`); macros, wiggle, auto-run and stop (`Scope::Macros`, Game Macros). |
| `src/views/copilot/macros.rs` | The hands thread: macros ("phrase: steps"), wiggle, auto-run, speed limiter by notches watching speed, target cycling (press, read screen, stop on the name); `Binds`, `Limiter`. |
| `src/views/copilot/screen.rs` | Screen text through Windows OCR (`Screen`, `System`, `Line`): GDI capture of the whole screen in overlapping tiles, `read_closer` at 2x for small text. Not Windows: says so. |
| `src/views/copilot/target.rs` | Pure target matching: fuzzy `names`, newly shown name `find`, `distance` parsing (m, km, O for 0), `distance_near`, `Kind`. |
| `src/views/copilot/keys.rs` | Key names (the game's own too) to scan codes and mouse inputs; `Input` trait; Windows `SendInput` and `GetAsyncKeyState`. |
| `src/views/copilot/live/action.rs` | `TriggerGameAction` gRPC call and its status answers. |
| `src/views/copilot/voice.rs` | Callouts spoken through the brain's `/api/speak` and Chat's player: `Speaker` (short queue, urgent lines cut in, stale lines dropped), `Voice` trait for fakes; `Where` (this computer or another of yours on the network). |
| `src/views/copilot/speak.rs` | Numbers and units as words. |
| `src/views/copilot/user_cfg.rs` | Adding and undoing the telemetry lines in the game's user.cfg, per channel folder, with the telemetry passphrase game 5.0 asks for (`passphrase`, `passphrase_beside`, `new_passphrase`). |
| `src/views/copilot/mining.rs` | Mining scan RS numbers: `Table` (ore, RS, rarity from page data `mining`, newer numbers from StarStrings), `decode`/`say` (ore and rock count), `asked` (the number in what you said). |
| `src/views/copilot/strings.rs` | The StarStrings customizer: `plan` lays the StarStrings lines you pick (`AREAS`) over the game's own text, checked line by line against a saved `Base` when the game is newer; `install`/`restore` (global.ini, user.cfg language line, backup, records in plugin-data/star-citizen/starstrings/); `needs_rebuild` on a new game build. |
| `src/views/copilot/zipread.rs` | Reads one file from a zip or the game's Data.p4k (zip64, zstd, CIG extras; encrypted files refused); `build` makes test archives. |
| `src/views/copilot/dash.rs` | The second-screen dashboard ("Dashboard screen"): `Board` (readings, last callouts, link, updated by the live loop), `Server` (plain HTTP on std sockets, port 7841 and up; this computer, the picked Tailscale device or home addresses only; 6-digit pairing code then a cookie; `/act/<id>` sends only `command::ACTIONS`), the page itself, `tailscale_devices` (from `tailscale status --json`), `second_monitor` and `open_on` (Edge app window, Windows). |
| `src/views/copilot/live/mod.rs` | The live loop: discover, stream, decode, callouts, record, reconnect with backoff. `Link` states for the page. |
| `src/views/copilot/live/gamelog.rs` | Follows Game.log for HUD notifications: armistice zone and monitored space (comms) as `Zones`. |
| `src/views/copilot/live/discover.rs` | The server address from the newest Game.log (LIVE, PTU, ...); local addresses only. |
| `src/views/copilot/live/client.rs` | gRPC over plain HTTP/2 (h2 on a one-thread tokio): `stream`, `request` (with the `authorization: Bearer` passphrase), `status_words`, `Framer`; a fake game server in its tests. |
| `src/views/copilot/live/pb.rs` | Minimal protobuf wire reader (and a writer for tests). |
| `src/views/copilot/live/decode.rs` | `TelemetryStreamResponse` to `Telemetry` (field numbers checked against CIG's 5.0 schema, units, proto3 zeros, armistice from the player's location); ship `Names` from page data. |
| `src/views/everyday.rs` | Everyday (view `everyday`): the today card, focus timer, receipt tracker and Sunday digest cards; Save as CSV; the local clock offset for the today card's times. |
| `src/views/everyday_state.rs` | Everyday's calls (`Req`), replies, and words (dates, times, money, weather), tested without a window. |
| `src/views/automations/` | Automations (view `automations`): ready-made routines from the Email, Calendar, Office, Files and Web plugins, added to Routines switched off. Own map: [src/views/automations/MAP.md](src/views/automations/MAP.md). |

## Everyday

Four cards, each with its own switch (the settings keys `todayCard`, `focusTimer`, `receipts`, `weeklyDigest`, shared
with Settings, Tools). `State::first_show` reads `/api/settings` and `/api/everyday/{today,focus,spending}` the first
time the page is drawn; every call is a `Req` the view runs through `Ctx::spawn`. Writes: `POST /api/settings`,
`/api/everyday/focus`, `/api/everyday/spending` (remove a line), `/api/digest/now`. Save as CSV fetches
`/api/everyday/spending.csv` straight from the brain (`fetch_csv`) to a path from the save dialog. The `focus-done`
event ends the timer. Focus lengths come from the page file's `data.focusMinutes`. Everyday keeps no plugin-data.

## Data kept outside the plugin folder

TACCO's data note for players (what it reads, keeps and sends; support and privacy contact; independence line), linked from its description: `docs/tacco-data.md`.

`<home>/plugin-data/<id>/` survives plugin updates: TACCO's `settings.json` and `recordings/session-NNN.jsonl`.
Removing a plugin leaves it.

## Knowledge files

A plugin may ship fact files (plugin.json `knowledge`, JSON lines, under `knowledge/`). The Plugins page installs them
like any file; only the brain reads them (`brain/src/knowledge.rs`). TACCO ships `knowledge/ships.jsonl`. An app
older than this key refuses the manifest, so mirror such a plugin to MouseWurX/lightsmith-plugins only after a
release that reads it.

## Catalog

`catalog/<id>/plugin.json` and `pages/*.json` per plugin; run `lightsmith-make-catalog` after any change, then mirror
the folder to MouseWurX/lightsmith-plugins.
