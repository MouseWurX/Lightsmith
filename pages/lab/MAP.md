# pages/lab: code map

The Lab page (egui). `src/lib.rs` holds the page and its tool list; `src/kit.rs` the shared bits (Net, cards, tables);
each tool is one file under `src/tools/`. Tests under `tests/` drive a tool against a fake brain (`tests/support`).

| Where | What |
|---|---|
| `src/tools/steps.rs` | Steps and pipelines: step cards, pipelines, the run records with Compare (now with lineage rows: Method, Parent model, Lesson sets, Made from, Cost) and the Lesson ledger (GET /api/lab/lineage) |
| `tests/learn.rs` | Steps and pipelines tests, including `steps_compare_shows_lineage_and_the_lesson_ledger` |

Other tools are listed by file name in `src/tools/mod.rs`; add a row here when you change one.
