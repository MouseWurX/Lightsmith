# Handoff: Quality dials in the Lab

The Models project's ask (forwarded by the owner, 8 Dec 2026): a "Quality dials" screen in the Lab where every cut
and squeeze choice can be flipped and you watch where quality drops. Branch `claude/project-thread-6dniil`.

Models' spec is to land in the Bob repo at `app/model-lab/specs/quality-dials/`. It was not there on 8 Dec, so the
numbers and file formats below are Lightsmith's until it arrives. Never change Bob; read the spec and change the
constants named here.

## Where it stands

Built and tested with fake engine programs. Not yet checked in the app, and nothing has run on a real model.

- **Screen**: Lab, Evaluate, Quality dials (`pages/lab/src/tools/dials.rs`). Model pick, the dials, the size estimate,
  Score this setting, the loss-per-part heatmap with its sweep, the history, the ladder and the engine features.
- **Routes** (group `lab-dials`, off by default like every new route group; `--rust lab-dials` or `all`):
  POST /api/lab/dials, /estimate, /clear, /ladder, /score, /sweep/plan, /sweep (`brain/src/lab_dials.rs`,
  `brain/src/lab_dials_run.rs`).

### How it works

- **Ladder (rungs)**: the model coded at each width once, as whole GGUF files in `<Lab models>/dials/<model>/rungs/`.
  Stock rungs (Q8_0, Q6_K, Q5_K, Q4_K, Q3_K, Q2_K) are made with `llama-quantize --pure`, with an importance matrix
  of the model made once. WickBook and trellis rungs (2, 3, 4 bits) come from the Models programs through
  `brain/specs/wickbook.json` and `trellis.json` (`ready: false` until Models sends the coders; the args contract
  is `{model} {bits} {out} {report} {work} {imatrix}`, the same recipe contract as heal, docs/lab-recipes.md).
  Healed copies of coded rungs (`<id>-healed.gguf`) come from the heal recipe when it is ready.
- **Parts** (`lab_dials::part_of`): attention (`blk.N.attn_*`), dense FFN and shared expert (`blk.N.ffn_*`),
  experts (`blk.N.ffn_*_exps`), word embeddings and output (`token_embd`, `output`), the word-pair table
  (`per_layer_token_embd`). Norms, biases and the router always come from the base rung (Q8_0 once made, else the
  model itself). A setting names a rung per part, or per part and layer (`exps.12`), which the heatmap sets.
- **Assembly** (`lab_dials::assemble`): one GGUF with every tensor copied from the rung its part is set to, the
  source's header settings kept (file type dropped, the setting written as `lightsmith.dials`). Plain file copying,
  no engine needed. Mixed per-tensor types are standard GGUF.
- **Quick test** (`score`): assemble, drift against the model's own saved next-word odds (`lab_quality.rs`, saved
  once and kept in `<lab>/dials/<model>/` until Free the disk), then the first 12 scorable held-out jobs
  (`<lab>/guards/held-out.jsonl`), one round at temperature 0, with lookup when the setting says so (the same lookup
  the Benchmarks' "with and without lookup" uses). Each result goes in `history.jsonl`.
- **Sweep**: everything at the base, one part (or one part and layer) at a time at each made rung, drift only, into
  `heatmap.json`, written after each cell so Stop keeps what is done. The time shown is a rough guess from the
  model's size: unproven in our lab, as we have yet to test.
- **Experts cut (0 bits)**: the least-used experts of each layer from the usage map's counts. Applied by the engine's
  skip key when it has one; else written into the router's bias when the model has one (like Peek inside's expert
  switch); else only the jobs see it, through Brain Engine's `/expert-mask`, and the drift says it doesn't.
- **Table tiers**: busiest 5%, next 15%, next 30%, rarest 50% of rows, from `<lab>/dials/<model>/table-rows.json`
  (`{ "uses": [count per row] }`, from Models' row-use counts). Dropping a tier needs the engine's row mask.

## Engine features (Lamplight's side, all optional)

The Lab looks for each key in `llama-server --help` (`lab_dials::ENGINE`); missing ones grey their dial with why.

| Feature | Key the Lab looks for (proposed) | Lamplight ask |
|---|---|---|
| Load-time expert skip | `LLAMA_EXPERT_KEEP` = a JSON file `{ "keep": [[expert ids per layer]] }` | Models' engine ask |
| Word-pair table row mask | `LLAMA_TABLE_KEEP` = a JSON file `{ "keep": [row ids] }` | A11 (PR 94) |
| Table stored in bands of widths | not used yet: bits per tier waits on it | A12 (PR 94) |

If Lamplight names the keys or file shapes differently, change `ENGINE` and `engine_env` in `lab_dials_run.rs`.
Bits per expert inside one layer (different widths within one stacked expert tensor) is not built: it needs an
engine change first.

## Not done (ask the owner before starting)

- **Long sweeps on a rented card.** Needs a Forge pod step (`model-lab/forge/pod/`) that makes the rungs, assembles
  and runs llama-perplexity on the pod, plus a Forge plan from the sweep card with the cost on the purchase card.
  Nothing rents until the owner presses Start. Local jobs on the home PC go through the npc job queue.
- Save an assembled setting as a Lab model (today the last one is `last.gguf`, overwritten by the next score).
- Models' spec: the 12 jobs (which ones), the row tiers, the rung widths, the quality bar for a setting.

## Tested

- `cargo test --release --locked -p lightsmith-brain --test lab_run -- "quality dials"`: the ladder (imatrix once,
  `--pure`, WickBook waiting), the quick test (assembled file has the source's tensors and bytes, setting in the
  header, history with drift and 2 jobs), the sweep (heatmap rows and cells, its file removed), Free the disk, and
  experts cut into the router bias (the cut expert's bias is -1e30, the rest untouched) with every plan check.
- `cargo test --release --locked -p lightsmith-brain --lib lab_dials`: parts by name, setting cleaning, tiers,
  keep lists, engine keys.
- `cargo test --release --locked -p lightsmith-page-lab --test dials`: bodies sent, heatmap cell, history Load, GPU
  offer, every card drawing.

Needs hardware: a real ladder and sweep on npc (through the job queue), real llama-perplexity drift on an assembled
file, time per cell, disk use of the reference odds on a big vocabulary.

## Code map

- `brain/src/MAP.md`: `lab_dials.rs`, `lab_dials_run.rs`
- `pages/lab/MAP.md`: Quality dials section
- `brain/tests/MAP.md`: `quality_dials_*` in `lab_run.rs`
- `brain/PORT.md`: group `lab-dials`
