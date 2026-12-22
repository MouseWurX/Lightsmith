# crates/pages/tools: code map

The Tools page and the Routines page, one crate (`lightsmith-page-tools`). Both are window pages against routes the
brain already answers; neither touches `crates/brain/`.

| What | Where | Brain routes |
|---|---|---|
| Shared kit: `Calls` (background GET/POST, in-flight tags), `card`, `row`, `pill`, `tabs`, `when`, `clean_path` | src/lib.rs | |
| Tools page: Folders, Commands, File jobs, Custom tools (made tools, tool packs), MCP servers, Schedules | src/tools.rs `ToolsPage` | GET /api/hands, GET /api/hands/schedules; POST /api/hands/{settings, recipes, run-recipe, stop, stop-all, hold, undo, mytools, sandbox, packs, mcp, schedules} |
| Pure helpers for Tools (run status, MCP status, undo words) | src/tools.rs (top) | |
| Routine model and every edit, no drawing (tables, fields and pins, add, wire, unwire, remove, duplicate, values a step can use, run states, n8n sniff) | src/graph.rs | tables come from GET /api/routines (`nodes`, `tools`, `groups`, `pins`, `accepts`) |
| App wording for step kinds, groups and tools (the brain's tables carry Bob's words) | src/graph.rs `kind_label`, `group_label`, `tool_label`; src/routines.rs `kind_what` | |
| Routines page: list, toolbar, blueprint canvas (boxes, pins, wires, pan, zoom, drag to wire), inspector (step fields, values, last run), routine panel (approve, switch, run, test, stop, runs, versions, delete), import with report | src/routines.rs `RoutinesPage` | GET /api/routines, ?id=, ?id=&run=; POST /api/routines { create, save, approve+hash, id+on, runNow, test, stop, rollback+version, remove, bringIn+start } |
| Canvas geometry (box size, pin places) | src/routines.rs `box_rect`, `pins_of`, `pin_pos`, `wire_list` | |
| Tests: fake brain answering with the real brain's recordings (crates/brain/tests/golden/hands.json, routines.json) | tests/support/mod.rs | |
| Tools page tests (bodies each action sends) | tests/tools.rs | |
| Routines page tests (canvas drags with the pointer, save, approve, import) | tests/routines.rs | |
| Screenshots for review (ignored unless asked: `SHOTS=dir cargo test --release -p lightsmith-page-tools --test shots -- --ignored`) | tests/shots.rs | |

Both pages sit in the rail's footer group, before Plugins and Settings: `crates/app/src/main.rs` `pages()`.

Bob's sources these follow (read from `git show aedd765:<file>`): app/public/hands.js (Settings, Hands),
app/public/routines.js, routine-nodes.js, routines.html (the Routines editor), app/src/hands-routes.js,
app/src/hands-routines.js, app/docs/ROUTINES.md.
