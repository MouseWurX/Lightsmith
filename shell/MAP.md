# Shell: code map

`lightsmith-shell`, the contract between the main window (`app/`) and its pages (`pages/*`). One file.

| Item in `src/lib.rs` | What it is |
|---|---|
| `Page` | The trait each page implements: `id`, `title`, `icon`, `slot`, `start`, `on_event`, `on_reply`, `show`. |
| `Ctx` | Shared state handed to every page each frame: `brain`, `go_to`, `open_chat`, `status`, `add_pages`, `remove_pages`. |
| `Ctx::spawn` | Runs a brain call off the drawing thread; the answer arrives at the page's `on_reply` with its tag. |
| `Ctx::open_chat` | Set with `go_to = Some("chat")` to open a saved chat in Chat (used by Projects). |
| `Reply`, `Slot`, `Brain` | A background call's answer; where a page sits in the rail; the brain client (`bob_talk::net`). |
