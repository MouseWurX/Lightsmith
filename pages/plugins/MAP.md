# Code map: the Plugins page (`pages/plugins/`)

| File | What it holds |
|---|---|
| `src/lib.rs` | The page: installed plugins, the catalog, install, update, remove, and "Keep a small model running while you play" on game plugins (saved to the brain's `keepModelWhilePlaying`). |
| `src/store.rs` | Where plugins live; catalog download and installs checked by size and SHA-256. |
| `src/spec.rs` | A plugin's page file, which puts one page in the rail. |
| `src/views/` | The views plugin pages name: games, adventure, journey, the Star Citizen co-pilot. |
| `src/bin/make-catalog.rs` | Rebuilds `catalog/catalog.json` from the files in `catalog/`. |
| `catalog/` | The source of the plugins repository's files. |

The manifest rules are `core/src/plugins.rs`, included here as the `rules` module.
