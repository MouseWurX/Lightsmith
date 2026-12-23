# Handoff: Find anything (Ctrl+K) and Help (F1)

Parity workstream 5 (docs/parity.md). Pull request #40, branch `claude/project-thread-5zwmfq`. Update this file as the
work moves; the newest state is at the top of "Where it stands".

## Where it stands

- 6 Dec 2026, later: main merged in (Tools, Routines, Settings forms and panels, themes). Help gained Tools and
  Routines topics, then Files and Models (later merges); Find anything lists new pages on its own.
- 6 Dec 2026: built, full build and tests pass on Linux, ready for review; the 3-system CI build is running. Merge
  once it is green.
- **Not yet checked in the app.** A person needs to press Ctrl+K (Cmd+K on a Mac) and F1 in the running window.

## Next steps

1. A person tries Ctrl+K and F1 in the real app on Windows, Mac and Linux.
2. Lab tools (Forge and the others) in Find anything: add `finds()` and `open_found()` to `crates/pages/lab` (calls
   `LabPage::open`). The Lab is an owner-review area, so this is its own small PR.
3. Set the Status row for workstream 5 in docs/parity.md once PR #29 lands.
4. Each new page adds a `## Title {#page-id}` topic to `crates/ui/help.md`, so F1 lands on it. Bob topics come over
   (rewritten) as their features do.

## Code map

Code map files for what this work touches: [crates/shell/MAP.md](../../crates/shell/MAP.md), [crates/app/MAP.md](../../crates/app/MAP.md),
[crates/ui/src/MAP.md](../../crates/ui/src/MAP.md), [crates/pages/help/MAP.md](../../crates/pages/help/MAP.md), [crates/pages/settings/MAP.md](../../crates/pages/settings/MAP.md),
[crates/pages/chat/MAP.md](../../crates/pages/chat/MAP.md), [crates/pages/plugins/MAP.md](../../crates/pages/plugins/MAP.md). The locations this work added or changed:

| Path | What it holds |
|---|---|
| `crates/shell/src/lib.rs` | `Findable`, and the optional `Page::words`, `Page::finds`, `Page::open_found` that feed Find anything |
| `crates/ui/src/find.rs` | Find anything: the ranking (`rank`, from Bob's find.js) and the dialog (`Find`) |
| `crates/ui/src/help.rs` | Help: the help.md reader (`parse`), the settings reference made from the catalog, search, the Help screen |
| `crates/ui/help.md` | The written Help topics (format in its header comment) |
| `crates/pages/help/` | The Help page in the rail (footer); opens a topic by id, falls back to Start here |
| `crates/app/src/main.rs` | Ctrl+K and F1 (`App::keys`), the Find anything field in the rail, `find_items` (every page plus its finds) |
| `crates/pages/settings/src/lib.rs` | `finds` and `open_found` for sections and settings (matched on label, description and Bob's old name) |
| `crates/pages/chat/src/lib.rs` | Chats in Find anything, opened with `open_chat` |
| `crates/ui/src/bin/lightsmith-shot.rs` | Also writes find.png and help.png |

## What failed or was left out

- Nothing failed. Lab tools were left out on purpose (owner review, see step 2).
