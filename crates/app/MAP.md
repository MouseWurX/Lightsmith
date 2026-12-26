# app: code map

Lightsmith's main window (the `lightsmith` binary).

| Where | What |
|---|---|
| `src/main.rs` `pages()` | Every core page, in rail order. Adding a page is one line here |
| `src/main.rs` `App::rail` | The navigation rail: Find anything field, main pages, footer pages, connection status. A page with its own menu (`Page::has_side_menu`, the Lab) gets the rail: the main menu tucks into a strip (`STRIP`) showing the start of each name, and a click on the strip brings it back (`main_menu`). Widths: `RAIL`, `RAIL_WITH_MENU` |
| `src/main.rs` `App::pages` (kept for the window's life) | Pages are built once and never rebuilt, so leaving a page and coming back keeps everything in it |
| `src/main.rs` `App::keys`, `open_help`, `open_item` | Ctrl+K (Find anything) and F1 (Help), taken before pages see them |
| `src/main.rs` `find_items` | Find anything's list: every page by title, then each page's `finds` |
| `src/main.rs` `App::pump`, `question` | Brain events and replies routed to pages; the brain's questions as a modal |
| `src/main.rs` `App::reminder` | A due reminder as a modal (Dismiss; the window comes to the front unless the reminder is quiet), from the `reminder` event |
| `src/main.rs` `App::mesh_cards` | Files and models other Mesh devices offer, and how each copy goes, in the corner over every page (`net-file*` events; drawn by `../ui/src/mesh_files.rs`) |
| `src/main.rs` `App::shown` (in `ui`) | Tells a page that comes back to the front (`Page::on_front`) |
| `src/main.rs` `apply_rail_changes` | Plugin pages added to or removed from the rail |
| `src/main.rs` `outside` | Open, reveal, copy, pick file or folder for the brain |
| `src/door.rs` | The lock screen over the whole window, Switch user in the rail, and the look that notices the lock closing by itself. `App::start_over` (main.rs) makes every page new when someone else is in. |
| `assets/lightsmith.svg` (source), `.ico`, `-256.png`; `build.rs`; `src/main.rs` `window_icon` | The app icon. `build.rs` puts the .ico into lightsmith.exe on Windows (Explorer, Start menu, taskbar, Installed apps); `window_icon` sets it on the window; the installer uses the same .ico (`SetupIconFile`) |
| `src/host.rs` | Finds a running brain or starts and stops it: bob-core `--window` (the Rust brain; no Node); `leave` stops the brain and, for a restart, opens the app again; `close_anyway` ends the program when the window never draws (minimized on Windows); answers its tagged stdout lines; sets the no-data-out switches (`../brain/src/no_data_out.rs`) |
