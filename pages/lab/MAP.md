# pages/lab: code map

The Lab page (`lightsmith-page-lab`): each Lab tool is a sub-item (`src/tools/mod.rs`), drawn against routes the
brain answers (`brain/src/lab*.rs`, `forge.rs`; see [../../brain/src/MAP.md](../../brain/src/MAP.md)). Changes to the
Lab need the owner's review (AGENTS.md).

This map covers the Forge so far; the other tools are one file (or folder) each under `src/tools/`, named after the
tool, and are still to be mapped.

| What | Where | Brain routes |
|---|---|---|
| Shared kit: `Tool`, `Net`, cards, muted text, numbers | src/kit.rs | |
| Forge tab: methods, Forge runs, the family table (`families_table`), Start a run and the purchase card | src/tools/forge.rs | GET /api/lab/forge, /api/lab/protocol, /api/lab/train-families; POST /api/lab/forge/{card, allow, start, stop} |
| New Forge run form, Train the whole model first (`Train`, `train_ui`, `need_ui`) | src/tools/forge/form.rs | POST /api/lab/forge/plan, /save |
| Where a model or dataset comes from; a looked-up model sends arch, modelType, paramsB | src/tools/forge/source.rs | POST /api/lab/forge/hf |
| Tests: fake brain (`tests/support`), Forge and its neighbours (`tests/forge.rs`), whole-model training and the family table, with pictures (`tests/train.rs`; `SHOTS=dir cargo test --release -p lightsmith-page-lab --test train -- --ignored`) | tests/ | |
