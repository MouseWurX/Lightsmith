# Files page: code map

The Files page (`lightsmith-page-files`): Bob's "Made by Bob" panel and References shelf in one page, plus "This computer" (instant file search by name), between Chat
and Lab in the rail. Parity workstream 3 in docs/parity.md. Window work only: the brain serves every route.

## Files

| File | What it holds |
|---|---|
| `src/lib.rs` | `FilesPage` (the `Page`): state, every action (select, open, reveal, save, remove, add), replies by tag, reload when the page comes back to the front, dropped files. `Shell` (open and reveal on this computer) and `System`, its real version. |
| `src/model.rs` | Plain data, no drawing or network: `Made` and `Ref` read from the brain's answers, filters (`MadeKind`, `shown_made`, `shown_refs`, `grouped`), wording (`size`, `ago`, `date`, labels) and `clean_error` (the brain's first-person errors in the app's voice), `Found` and `IndexState` (instant file search answers; `can_open` keeps programs and scripts to Show in folder). Unit tests. |
| `src/pics.rs` | Pictures: `decode` (orientation applied), `to_color_image`, `prepare` (upright, 2048 px, JPEG rewritten to drop camera details) and the `Pics` cache with three worker threads. Byte GET and POST helpers (connect time limit only). Unit tests. |
| `src/view.rs` | Drawing: header and tabs, the made-file list (`show_rows`) and preview pane, the shelf grid and detail pane, the add card, the "This computer" tab (`computer`, `found_pane`: search box, index status line, rows, Open, Show in folder, Copy path), empty and failed states. |
| `tests/fake_brain.rs` | The page against a fake brain on 127.0.0.1; screenshots with `LIGHTSMITH_SHOT_DIR`. |

## Routes used

| Route | Where |
|---|---|
| `GET /api/made?limit=200` | `load_made` (tag `made`) |
| `GET /api/thumb?path=`, `GET /api/file?path=` | `view.rs` through `Pics::get` |
| `GET /api/file/peek?max=65536&path=` | `select_made` (tag `peek:<path>`) |
| `GET /api/refs`, `GET /refs/<file>` | `load_refs` (tag `refs`); pictures through `Pics::get` |
| `POST /api/refs?kind=&name=` (bytes) | `add_pictures` (tag `add`) |
| `POST /api/refs/update` | `save_ref` (tag `update:<id>`) |
| `POST /api/refs/delete` | `remove_ref` (tag `delete:<id>`), only on the second press |
| `GET /api/core/find-files?limit=100&q=` | `find_tick` (tag `find:<q>`), 150 ms after typing stops; the brain's instant file search ([crates/brain/src/file_index/MAP.md](../../brain/src/file_index/MAP.md)). `open_found_path` / `open_found_here` also open Ctrl+K's file results. |

Events: `made` reloads the made list; `quick-connected` reloads both.
