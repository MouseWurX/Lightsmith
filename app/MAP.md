# app: code map

Lightsmith's main window (the `lightsmith` binary).

| Where | What |
|---|---|
| `src/main.rs` `pages()` | Every core page, in rail order. Adding a page is one line here |
| `src/main.rs` `App::rail` | The navigation rail: Find anything field, main pages, footer pages, connection status |
| `src/main.rs` `App::keys`, `open_help`, `open_item` | Ctrl+K (Find anything) and F1 (Help), taken before pages see them |
| `src/main.rs` `find_items` | Find anything's list: every page by title, then each page's `finds` |
| `src/main.rs` `App::pump`, `question` | Brain events and replies routed to pages; the brain's questions as a modal |
| `src/main.rs` `App::reminder` | A due reminder as a modal (Dismiss; the window comes to the front unless the reminder is quiet), from the `reminder` event |
| `src/main.rs` `App::mesh_cards` | Files and models other Mesh devices offer, and how each copy goes, in the corner over every page (`net-file*` events; drawn by `../ui/src/mesh_files.rs`) |
| `src/main.rs` `App::shown` (in `ui`) | Tells a page that comes back to the front (`Page::on_front`) |
| `src/main.rs` `apply_rail_changes` | Plugin pages added to or removed from the rail |
| `src/main.rs` `outside` | Open, reveal, copy, pick file or folder for the brain |
| `src/door.rs` | The lock screen over the whole window, Switch user in the rail, and the look that notices the lock closing by itself. `App::start_over` (main.rs) makes every page new when someone else is in. |
| `src/host.rs` | Finds a running brain or starts and stops it: bob-core `--window` (the Rust brain; no Node); restarts the app on the brain's `restart`; answers its tagged stdout lines; sets the no-data-out switches (`../brain/src/no_data_out.rs`) |
