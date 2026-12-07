# Lab page: code map

The Lab page (`pages/lab`, crate `lightsmith-page-lab`). Each tool in the Lab's list is one module in `src/tools/`,
listed in order in `src/tools/mod.rs`; the first line of each file says which of Bob's pages it ports. Changes to the
Lab need the owner's review (AGENTS.md). The brain side is in [../../brain/src/MAP.md](../../brain/src/MAP.md) (the
Lab section).

| File | What it holds |
|---|---|
| `src/lib.rs` | `LabPage`: the tool list, loading `/api/lab`, and hand-offs between tools (`Net::hand`, a tool's `receive`) |
| `src/kit.rs` | The `Tool` trait, `Net` (a tool's calls to the brain), small drawing helpers |
| `src/tools/build.rs` | Model builder (Bob's Make a brain): jobs, the five steps, plan and estimate, Start |
| `src/tools/build/recipe.rs` | The recipe in Bob's shape, plus Lightsmith's own fields (cut `steps`, `fit`, `oddQ2`), jobs, templates, devices |
| `src/tools/build/squeeze.rs` | Cutting in steps, more ways to squeeze, the methods not here yet (`NOT_YET`), and the hand-off of a cut recipe to the Forge |
| `src/tools/build/save.rs` | Saving results from Compare |
| `src/tools/forge.rs`, `src/tools/forge/*.rs` | The Forge: every way to make a model, the form that writes a Forge plan (`form.rs`, including `score` and each model's `from`), home ways |
| `src/tools/*.rs` (the rest) | One Lab tool each; see the first line of the file |

Tests: `tests/*.rs` against a fake brain (`tests/support/mod.rs`); `tests/make.rs` covers the Model builder,
`tests/forge.rs` the Forge.

Handoffs: [cut-and-squeeze.md](../../docs/handoffs/cut-and-squeeze.md).
