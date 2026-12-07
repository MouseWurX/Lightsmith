# pages/lab: the Lab page

The Lab page's tools, one file each under `src/tools/` (Bob's Lab screens, in standard terms). The brain side of each
tool is in `../../brain/src/lab*.rs` (see `../../brain/src/MAP.md`). Changes to the Lab need the owner's review.

| File | What it holds |
|---|---|
| `src/kit.rs` | Shared pieces: cards, buttons, run rows, number text, `drift_line` (a made model's drift from its parent) |
| `src/tools/ladder.rs` | Quantization ladder: the table (perplexity, KLD, same top token, the quality bar), `bar_line` |
| `src/tools/evals.rs`, `src/tools/evals/board.rs` | Benchmarks (Challenges): packs, Held-out jobs (3 rounds, `swing_line`), your own packs, the scoreboard |
| `src/tools/build.rs` | Model builder (Make a brain): the recipe, its run and report (drift from the parent included) |
| `src/tools/overview.rs` | My Lab: what each finished job made |

Tests: `tests/*.rs` (no window; fake Lab views from `tests/support`).
