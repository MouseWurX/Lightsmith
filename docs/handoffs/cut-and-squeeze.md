# Handoff: more cut and squeeze methods (Lab gaps 9 and 10)

From the Models project's Lab gap list (Bob repo `app/model-lab/tutorials/gaps.md`, items 2, 4, 5 and 6 there; 9 and
10 in the owner's list of 7 December 2026). Changes to the Lab need the owner's review.

## What is in

| Method | Where it runs | How |
|---|---|---|
| REAP scoring as a cut method | This computer | Lamplight (Brain Engine) reads the lessons with `expert_trace` and `expert_trace_mass` (Lamplight patch 0009). Score = router weight x size of what the expert wrote, averaged per pick (arXiv 2510.13999). Keeps the N highest per layer. An engine without mass stops the job and says why; it never falls back to counts quietly. |
| Cut in steps | This computer | Each step is ranked again (counts or REAP) on the model left by the step before, then cut (and folded, when ticked). A step's file is removed once the next one is made. Up to 4 steps before the last; not with Try it first or the coverage cut. |
| Q2_K | This computer | Added to the Model builder only (Bob's running-type table is untouched). For models of 35B and up, after a quality check (the Lab's quality rule). |
| Q2_0 for odd shapes | This computer | For 2-bit files: parts whose rows aren't a multiple of 256 but are of 64 go to llama-quantize as q2_0 in a `--tensor-type-file` (anchored names). Router, word table and output head keep llama-quantize's picks. |
| Bits by part (fit a size) | This computer | llama-quantize `--target-size <bytes> --state-file` (Lamplight 0217, from upstream llama.cpp #15550 by Ed Addario). One more file at the size set in GB. An older llama-quantize is refused with the reason. |
| Rented GPU | Forge | Target hardware, "A rented GPU (Forge)": Open in the Forge fills the Forge form (one model per step, each `from` the one before; the running files; REAP or counts as `score`). Nothing rents until the owner presses Start on the Forge's purchase card. Start in the Model builder is off while a rented GPU is picked. |
| GPTQ rounding, trellis codes, busy/rare experts | Not yet | Listed greyed in the Model builder with why (see Next). |

The Forge plan gains `score` (`reap` or `mass`; pod/run.sh already reads it). A form with no `score` key keeps the base
plan's own. The Forge form now sends `from` for every model after the first, as its own wording ("made from the last
one") always said.

## How it was tested

- `cargo test --release --locked -p lightsmith-brain --test lab_run`: 39 of 39, two new. A REAP cut in two steps with a
  Q2_K file, Q2_0 for odd shapes and a fitted file, against fake engines (the fake Lamplight answers the mass request
  with a trace sized to the model it serves); an engine without mass; an old llama-quantize; the plan's step checks.
- `cargo test --release --locked -p lightsmith-brain --lib`: `lab_reap`, `lab_squeeze` and the Forge's `score`.
- `cargo test --release --locked -p lightsmith-page-lab`: all pass; new: the recipe sent with REAP, steps, Q2_K, Q2_0
  and fit, every step drawn with them, and the Forge filled from the Model builder.

Not yet checked in the app. Needs the owner (or hardware):

- A REAP cut on a real MoE model on npc with Lamplight 48: that the trace carries `mass` from `/completion`
  (non-stream), the time it takes, and that the cut model passes the Lab test.
- Q2_0 for odd shapes on a model with odd widths (Flash-Next's 640-wide experts), and that the file loads.
- `--target-size` on a real model: the time, and the size it lands on.
- Whether any of these beat a stock file of the same size: unproven in our lab, as we have yet to test.

## Next

1. GPTQ and trellis: no program in Lightsmith or Lamplight writes them today. Looked for open-source programs to
   wrap (Dec 7): Brevitas (AMD) does GPTQ but exports only Q8_0, Q4_0, Q4_1 and Q4_K, not the 2-bit types where the
   Lab's measured gains are. Nari Labs released NariQ files and the loader (Lamplight 0139), not the encoder; the
   QTIP research code writes its own checkpoint format, not the NariQ format Lamplight loads. The Models project's
   GPTQ-to-q2_0 and trellis kits (Bob draft branches) are the programs that fit. Once Models hands them over as
   programs with the `crates/brain/src/lab_spec.rs` contract (docs/lab-recipes.md), wire them here: a spec JSON in
   `crates/brain/specs/`, a Model builder option in `crates/pages/lab/src/tools/build/squeeze.rs` (`NOT_YET`), a step in
   `lab_plans.rs`.
2. Busy/rare expert split: waits for Lamplight's split (draft Lamplight PR 46, "0172" in Bob's notes) to be released.
3. A quantize-only rental: the Forge makes running files only for the models it cuts. Bob's draft PR 450 (Lab
   Workbench) started a quantize-only rental; not ported.
4. Done: the Forge's `receive` now ticks each model's fold when the Model builder's cut folds (rung `fold` came with
   the Forge ways PR 64).

## Code map

- `crates/brain/src/lab_reap.rs`, `crates/brain/src/lab_squeeze.rs` (new); `crates/brain/src/lab_plans.rs` (the plan's new steps and checks),
  `crates/brain/src/lab_run.rs` (`reap`, `count` on a step's file, `cut` removing a step file, `quantize` with q2_0 and fit),
  `crates/brain/src/lab_jobs.rs` (`clean_recipe` keeps the new fields), `crates/brain/src/forge.rs` (`score`). See
  [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), the Lab section.
- `crates/pages/lab/src/tools/build/squeeze.rs` (new), `build.rs`, `build/recipe.rs`, `forge.rs` (`receive`),
  `forge/form.rs` (`score`, `from`). See [crates/pages/lab/MAP.md](../../crates/pages/lab/MAP.md).
- Tests: `crates/brain/tests/lab_run.rs`, `crates/pages/lab/tests/make.rs`, `crates/pages/lab/tests/forge.rs`.

## Credits

REAP: Lasby et al., "REAP: Router-weighted Expert Activation Pruning" (arXiv 2510.13999); the numbers come from
Lamplight 0009, the same as Bob's Forge `pod/reap.py` and `pod/keep.py`. Bits by part: upstream llama.cpp #15550 by
Ed Addario (MIT), in Lamplight as 0217. Q2_0 for odd shapes: the Models project's finding on Flash-Next (Bob
`app/model-lab/AGENTS.md`, section 4).
