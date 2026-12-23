# shell: code map

The contract between the main window (`app/`) and its pages (`crates/pages/*`). One file.

| Where | What |
|---|---|
| `src/lib.rs` `Page` | The trait every page implements: id, title, icon, rail slot, start, events, replies, `show`. Optional: `words`, `finds`, `open_found` (Find anything), `full_window`, `removable`, `on_front` (the page came back to the front: re-read settings kept elsewhere), `has_side_menu` and `side_menu` (a page menu drawn in the rail) |
| `src/lib.rs` `Ctx` | Shared per-frame state: the brain client, `go_to`, status line, pages to add or remove, `spawn` for background brain calls |
| `src/lib.rs` `Findable` | One thing a page offers to Find anything (label, kind, words, key) |
| `src/lib.rs` `Reply`, `Slot` | A background call's answer; Main or Footer group of the rail |
| `src/lib.rs` `reminder_words`, `reminder_pops_up` | A `reminder` event's title and line under it, and whether it brings the window to the front |
