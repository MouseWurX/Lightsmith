# Code map: pages/plugins

The Plugins page (catalog, install, update, remove) and the views that installed plugins put in the rail. Plugins
bring data and settings, never code: each page file names one of the views below, which Lightsmith draws itself.

## The plugin host

| File | What it does |
|---|---|
| `src/lib.rs` | The Plugins page: reads the catalog when you open it, installs, updates, removes, and brings the rail in line with the plugins folder (`rescan`). |
| `../../core/src/plugins.rs` (module `rules`) | Manifest and catalog rules, shared with the brain's front door. |
| `src/store.rs` | The plugins folder: staged install checked by size and SHA-256, swap on update, remove, tidy after a crash. |
| `src/spec.rs` | A plugin's page file (`id`, `title`, `icon`, `view`, `data`). |
| `src/views/mod.rs` | `KNOWN` views and `make`; an unknown view shows "needs a newer version". |
| `src/bin/make-catalog.rs` | Writes `catalog/catalog.json` from the plugin folders (`ORDER`). |
| `catalog/<id>/` | The source of every catalog plugin; copied to MouseWurX/Lightsmith-plugins. |
| `src/tests.rs` | End to end against a fake catalog and home; the shipped catalog matches its files. |

## Views

| View | Files | Plugin |
|---|---|---|
| `games` | `views/games.rs` (drawing), `views/games_state.rs` (state, tested) | Games |
| `adventure` | `views/adventure.rs`, `views/kit.rs` (shared drawing helpers, `plain` strips emoji) | Adventure |
| `journey` | `views/journey.rs` | Journey |
| `sc-copilot` | `views/copilot.rs`, `views/copilot/` (feed, callouts, speech, user.cfg) | Star Citizen co-pilot |
| `everyday` | `views/everyday.rs` (drawing, CSV save, local clock offset), `views/everyday_state.rs` (calls, replies, words, tested) | Everyday |

### Everyday

Four cards, each with its own switch (the settings keys `todayCard`, `focusTimer`, `receipts`, `weeklyDigest`, shared
with Settings, Tools). `State::first_show` reads `/api/settings` and `/api/everyday/{today,focus,spending}` the first
time the page is drawn; every call is a `Req` the view runs through `Ctx::spawn`. Writes: `POST /api/settings`,
`/api/everyday/focus`, `/api/everyday/spending` (remove a line), `/api/digest/now`. Save as CSV fetches
`/api/everyday/spending.csv` straight from the brain (`fetch_csv`) to a path from the save dialog. The `focus-done`
event ends the timer. Focus lengths come from the page file's `data.focusMinutes`.
