# Handoff: Quality dials in the Lab

The Models project's ask (forwarded by the owner, 8 Dec 2026): a "Quality dials" screen in the Lab where every cut
and squeeze choice can be flipped and you watch where quality drops. Branch `claude/project-thread-6dniil`, PR 95.

The spec is Models': Bob `app/model-lab/specs/quality-dials/` (README.md, setting.schema.json, example-pieces.json,
SCORING.md, LAMPLIGHT.md; Bob PR 477) and the quick check (`specs/quick-check.md`, `quick-check.json`,
`quick-check/JOBS-FORMAT.md`; Bob PR 472). Never change Bob; read the spec there. The Bob repo is outside the GitHub
scope here: read it through raw.githubusercontent.com on the PR's head branch.

## Where it stands

Built to the spec's build step 1 plus the switches, tested with fake engine programs. Not yet checked in the app, and
nothing has run on a real model or card.

- **Screen**: Lab, Measure, Quality dials (`crates/pages/lab/src/tools/dials.rs`).
- **Routes** (group `lab-dials`, off by default like every new route group): POST /api/lab/dials, /estimate, /name,
  /clear, /fill, /drift, /jobs, /sweep/plan, /sweep, /save (`crates/brain/src/lab_dials.rs`, `crates/brain/src/lab_dials_run.rs`).

### How it works

- **Setting**: the spec's shape (setting.schema.json): `base`, `groups` (attn, linattn, ffn, experts, layer:N,
  kind:K), `parts`, `experts.cut`, `tables`, `heal`, `lookup`. Most specific wins (base, groups in order, tables,
  parts). Hash: sha256 of the canonical JSON (keys sorted, no spaces) without name and note, first 16 hex
  (`lab_dials::setting_hash`). Lightsmith adds `tables.keep_top` (word-pair rows kept, Lamplight A11); Models may want
  it in the schema.
- **Cache** `<lab>/dials/<parent sha256, first 16>/`: manifest.json, pieces.json, `pieces/stock/<TYPE>/<part>.bin`,
  `hess/imatrix.gguf`, `ref/quick.kld` + `ref/quick.json` (text sha256 pinned), `ref/bar/<TYPE>.json` (whole-file
  drift and jobs), `runs/<hash>.json`, `sweeps/<id>.json`. `<lab>/dials/parents.json` remembers each parent's sha256 by
  path, size and time.
- **Fill** (`dials-fill`): one `llama-quantize --imatrix --pure` run a stock type (Q8_0, Q6_K, Q4_K, Q3_K, Q2_K,
  IQ2_XXS), each part's bytes cut out as a piece with its real ggml type. Differs from Models' dials_cache.py in one
  way: an expert tensor is one piece, not one per expert (per-expert pieces come with A2/A3).
- **Quick drift** (`dials-drift`): wikitext-2 `wiki.test.raw` (fetched once from the ggml-org/ci dataset into
  `<lab>/texts/`, or put there by hand), reference `-c 2048 --chunks 4 --kl-divergence-base`, candidate without
  `--chunks`. Keeps mean KLD ±, median, same top. The base file and the bar file (nearest whole stock file at or above
  the size) are measured once each; the verdict is closer / same / further with margin max(2 x combined ±, 10% of the
  bar). A new drift stops one still running; the screen starts one about a second after the dials stop.
- **Quick jobs** (`dials-jobs`): the 12 ids in `quick-check.json` (built-in copy in `crates/brain/specs/`, a copy in
  `<lab>/specs/` wins), found by `id` in the held-out file. Runs on the bar file once, then the setting. Result in the
  JOBS-FORMAT shape; verdict drop / fault / ok; result finalist / drop / not measured.
- **Cut experts**: with `LAMPLIGHT_EXPERT_SKIP` in the engine's --help, the keep file goes to every program (exact).
  Before that, the drift is the uncut file, and the cut's cost comes from the server path (SCORING.md section 2) via
  the `cut-drift` recipe (`crates/brain/specs/cut-drift.json`, ready:false). The jobs get the cut through Brain Engine's live
  mask (0001).
- **Word-pair rows** (A11/A11b): with LLAMA_TABLE_KEEP and LLAMA_TABLE_COUNT in --help, the parent runs once with
  LLAMA_TABLE_COUNT; rows ranked by reads (`ref/table-rank.u32`); `LLAMA_TABLE_KEEP_TOP=P` per setting. A
  `table-keep` sweep measures 50/20/5%.
- **Sweeps** (`dials-sweep`): lower one (default: the smallest made width) or raise one (default: Full), by layer, by
  kind, or the parts of one layer, against the current setting. Each cell measured on its own.
- **Save as file** (`dials-save`): GGUF plus `.dials.json` in the Lab's models folder.

## Waiting on others

| What | On whom |
|---|---|
| WickBook and trellis pieces, the predicted map, heal of a setting | Models: dials_cache.py (wickbook/trellis stages, Bob PRs 473/475), heal recipe; WickBook gates |
| The cut-drift recipe in the Lab (cut_drift.py, needs numpy) | Models: ship it as a recipe; Lamplight 0015 prompt odds in the release |
| Load-time expert skip A4, expert groups A3, row tiers A5 | Lamplight PR 84 (off by default) in a release |
| Row mask A11, counts A11b | Lamplight PR 83 in a release |
| Bits per expert (A2/A3), merged experts, word-pair tiers (A5) | Lightsmith, once the engine and pieces are there |
| Rental sweeps (Forge pod step plus a plan with its cost) | Not built; needs the owner's go |

## Checked

- `cargo test --release --locked -p lightsmith-brain --test lab_run -- "quality dials"` (2 pass)
- `cargo test --release --locked -p lightsmith-brain --lib -- lab_dials lab_quality lab_spec`
- `cargo test --release --locked -p lightsmith-page-lab --test dials` (picture: `SHOTS=dir ... -- --ignored`)
- Full suite: GitHub CI on the PR.

Unproven in our lab, as we have yet to test: everything on a real model, the time guesses, the bar file choice.

## Code map

crates/brain/src/MAP.md (`lab_dials.rs`, `lab_dials_run.rs`, `lab_quality.rs`), crates/brain/tests/MAP.md (`lab_run.rs`),
crates/pages/lab/MAP.md (Quality dials), crates/brain/PORT.md (lab-dials row), crates/brain/specs/ (quick-check, dials-cache, cut-drift).
