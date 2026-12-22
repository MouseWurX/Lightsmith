# crates/brain/src/file_index: code map

Instant file search: a name index of the user's folders, searched fuzzily in milliseconds. Lightsmith's own (Bob had
none). On by default (`is_on`: on unless the config.json key `fileSearch` is false; owner's rule of 8 Dec 2026) (Settings, Tools, "Instant file search"), saved through
`POST /api/core/config` and read fresh on every call. Handoff: [docs/handoffs/file-search.md](../../../../docs/handoffs/file-search.md).

| File | What it holds |
|---|---|
| `mod.rs` | `plan` (settings to folders: `fileSearchFolders`, else the home folder, plus every `readRoots` folder; `fileSearchSkip`; the saved copy at `<dataDir>/file-index.bin`). `Service`: the index in use and the background thread (`want` starts, keeps or stops it; `keep` loads the saved copy, walks, swaps in, saves, waits two minutes, again). `shared` (the one per computer), `start_if_on` (bob-core calls it at start). `get_route` (`GET /api/core/find-files?q=&limit=&kind=&folder=`, every indexed folder). `tool` / `tool_on` (find_files: readable folders only, secret files left out, each row checked on disk) |
| `index.rs` | `Index` (names in one byte block, folder links, size, change time), `Builder`, `Query::parse` (words in any order, "exact", `*.ext` wildcards, a word with / matches the path, kind, folder), `Index::search` (parallel scan, top results kept in a small heap; typo pass only when nothing matches in order) |
| `fuzzy.rs` | `in_order` (letters in order with gaps, word-start and run bonuses; fzf's forward-then-backward window), `edits_within` (typos: one edit up to 7 letters, two from 8), `glob`, `contains` |
| `walk.rs` | `Fs` (the file system; `RealFs`, and `fake::FakeFs` for tests), `walk` (parallel; a folder whose change time hasn't moved keeps its rows from the last walk), what is never walked into (dot folders, `node_modules`, the bins, caches under AppData and Library, folders holding `CACHEDIR.TAG`) |
| `store.rs` | `save` and `load` of the index (own small format, written beside and renamed over) |

Where it plugs in elsewhere:

| Where | What |
|---|---|
| `../lib.rs` `ROUTES`, `ALWAYS` | The route, group `find-files`, always on |
| `../../../core/src/main.rs` | `start_if_on` after the brain is made |
| `../agent/find_files.json`, `../agent/tools.rs` (`Groups::with_find_files`, `front_names`, `usable`, `raw_schema_on`), `../agent/flow.rs` (where the groups are made) | The find_files schema (Lightsmith's own, beside the generated toolbox.json); offered after list_folder while the setting is on |
| `../agent/run_tools.rs` (`is_look`, `summary`, `run`) | find_files is a look; its chat line is "find <name>" |
| `../core_config.rs` (`KEYS`, `check`) | `fileSearch`, `fileSearchFolders`, `fileSearchSkip` |
| `../../../ui/settings-catalog.json`, `../../../pages/settings/routes.json` | The three settings rows and where they are saved |
| `../../../ui/help.md` (`#file-search`) | The Help topic |
| `../../../ui/src/find.rs`, `../../../app/src/main.rs` | Ctrl+K file results (the route, `limit=6`) |
| `../../../pages/files/` (`find_tick`, `computer` view) | Files page, "This computer" tab (the route, `limit=100`) |
| `../../../brain/tests/prompts.rs`, `../../../brain/tests/live.rs` (`without_find_files`) | The Node parity tests check find_files sits right after list_folder, then takes it out (Node has no such tool) |

Tests: in each file (`cargo test -p lightsmith-brain --lib file_index`), on made-up trees; `a_million_names_answer_quickly`
prints search times on a made-up index of one million names (`-- --nocapture`).
