# pages/help: code map

The Help page (rail footer). Content and drawing live in `ui` (`ui/help.md`, `ui/src/help.rs`).

| Where | What |
|---|---|
| `src/lib.rs` `HelpPage` | The page: `open(id)` shows a topic (Start here when unknown); `finds` lists every topic for Find anything |
| `src/lib.rs` `ID`, `HOME` | "help", and the fallback topic "start" |
