# Handoff: Tools page and Routines page (parity workstreams 9 and 10)

Branch `claude/project-thread-xrv25a`. Updated 6 December 2026.

## Where it stands

- Tools page (Bob's Hands section) and Routines page (Bob's Routines editor) are built in `pages/tools` and added
  to the rail's footer group in `app/src/main.rs`.
- Routines has a blueprint-style editor: boxes with typed pins, white "then" wires and coloured value wires, drag to
  wire, drop a "then" wire on the grid to add a step there, pan, zoom, undo and redo, keyboard shortcuts.
- Import takes an n8n workflow or a saved routine and shows the brain's report (needs fixing, works differently, left
  out, which start to use).
- Verify command passes on Linux (cloud). 22 page tests plus 25 unit tests; screenshots in tests/shots.rs.
- **Not yet checked in the app.** Done means a person used both pages in the running app.

## Code map locations

- [pages/tools/MAP.md](../../pages/tools/MAP.md): every part of both pages and the routes each one calls.
- `app/src/main.rs` `pages()`: the two lines that add the pages.
- Brain side these pages call: `brain/src/hands.rs` (GET /api/hands), `brain/src/routines.rs` (GET and POST
  /api/routines), and `brain/PORT.md` rows "hands", "hands: schedules", "hands: writes", "routines".

## Next steps

1. Owner checks both pages in the app against Bob's brain in the kit (every route here is answered by it).
2. The Rust brain answers only part of this today: GET /api/hands and GET/POST /api/routines are ported; the Hands
   writes and schedules are not; Run now, Test and n8n import answer 501 there (brain/PORT.md). Porting
   `public/n8n-import.js` into the Rust brain is brain work for the brain-port thread.
3. Error and status texts that come from the brain (for example MCP problems, routine trigger words) still carry
   Bob's wording ("replicant matrix", "Bob"). The window shows them as given; rewording belongs to the brain port.
4. Automation plugins (email, office and so on) are planned on top of Routines as plugins with ready-made routines.

## What failed or was left out

- The canvas checks problems only on save (the brain's checkRoutine); unsaved edits show "Save to check".
- No file picker: Import takes a typed path or pasted text. Folders are typed or picked from the suggestions.
- Bob's Sort and rename rules, hard limits, Office helpers, browser and password check stay in Settings, Tools and
  permissions (the raw-JSON settings thread), not on this page.
- Tested only in the cloud on Linux with a fake brain; Windows and Mac draw the same egui code (unproven in our lab,
  as we have yet to test).
