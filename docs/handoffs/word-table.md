# Word-table training (handoffs issue 52)

Models' spec: Bob draft PR 490, `app/model-lab/specs/word-table-train.md` and `.json` (13 Dec 2026). Model 1 trains only
Qwen 4's word-pair table (`per_layer_token_embd`, 160M rows x 128): the rows the lessons read change, every other weight
stays frozen, and the trained table goes into the stock GGUF, so the stock file is the exact way back. The recipe is
Models'; Lightsmith builds the tooling.

## Where it lives (code map)

| Piece | Code | Map |
|---|---|---|
| 1. Training: frozen FP8 backbone, sparse row updates, table in CPU RAM (or on disk) | `model-lab/forge/pod/table_train.py` | [model-lab/MAP.md](../../model-lab/MAP.md) |
| 2. Trace import, tool-name map, teacher data switch (D4 a warning) | `model-lab/forge/pod/table_lessons.py`, `table-tools.json` | same |
| 3. One tensor into an existing GGUF, the rest byte for byte | `model-lab/forge/pod/gguf_swap.py` | same |
| 4. Held-out jobs, stock against trained, bad-tool-call rate | `brain/src/lab_table.rs` `compare`, POST /api/lab/wordtable/compare | [brain/src/MAP.md](../../brain/src/MAP.md) |
| Lab job "Train word table" (Make a brain card, run kind `wordtable`) | `brain/src/lab_table.rs`, `pages/lab/src/tools/build/wordtable.rs` | brain and [pages/lab/MAP.md](../../pages/lab/MAP.md) |
| Recipe | `brain/specs/word-table-train.json` (Models' file, `ready: true`, program `table_train.py`) | [docs/lab-recipes.md](../lab-recipes.md) |
| Forge plan for the rented card | `model-lab/forge/pod/run.sh` (`plan.table_train` block), `forge.mjs`, `plans/word-table-1.json` | model-lab |

A built-in recipe's program is now looked up in the Lab's `specs/` folder first, then in the Forge's `forge/pod/`
(`lab_spec::program`), so one program file serves the Lab job and the rented card.

## How it runs

- **Through the Lab**: Make a brain, Train word table. Stock file (a Qwen 4 GGUF), the folder of BF16 safetensors it was
  made from, then a Lab lesson set or a traces folder (imported first, teacher data on by default). Start runs import
  then `table_train.py`, which writes `<Lab models>/wordtable/<name>/<stock>-wordtable.gguf`. It needs an 80 GB card;
  on a smaller card the program stops at the model load or the first step.
- **On a rented card**: `node forge.mjs --plan plans/word-table-1.json` (or the Lab's Forge). The pod downloads the BF16
  weights, the stock GGUF and the traces (pinned commit), imports, runs the fit check, then trains; the GGUF and
  `train-report.json`, `import-report.json` come home to `out/bobs/<name>/`. `fit_only: true` stops after the fit check.
- **Compare**: point the card's compare at two folders of held-out job result files (one file per round, Bob
  `specs/quick-check/JOBS-FORMAT.md`). Verdict: answers pass when trained's average is at least stock's less 5 jobs; bad
  tool calls = `slips` + `retries`, as a rate when rows carry `calls`; "30% fewer" is the bar to move on. Fewer than 3
  rounds a side is "not measured"; a missing job or a failed format check is a fault.

## Where it stands (14 Dec 2026)

- Built. Tested: `python3 selftest_table.py` (CPU, tiny model: import and mapping, D4 switch, held-out guard, FP8
  freeze, loss falls, only read rows change, frozen weights unchanged, GGUF swap byte-identical outside the table);
  `cargo test -p lightsmith-brain lab_table`, `cargo test -p lightsmith-page-lab --test wordtable`.
- Not yet checked in the app. Not run on a card: unproven in our lab, as we have yet to test. Nothing rented
  (Models: no rental until this lands and RunPod is above the $10 floor).

## Next steps and open questions

1. The Pi trace format was read from the dataset at commit `cca25e6`. T1 (last test run passed) is a heuristic on the
   trace's own test output; Bob's scorer found 307 clean. Compare counts on the first real import.
2. Real model unknowns, all caught by the fit check: whether transformers 5.22.1 loads qwen4exp (`trust_remote_code`),
   whether the table is an `nn.Embedding` the program can stand in for (it says so if not), and whether the model takes
   `logits_to_keep` as a list of positions.
3. The tool-job runner that writes held-out result files (with `slips`, and ideally `calls` and `retries`) is not in
   Lightsmith yet (Bob's do-jobs.mjs, JOBS-FORMAT.md step 3). Until then the compare reads files from that runner.
4. `plans/word-table-1.json` has FILL-ME for the BF16 repo and the stock Q4_K_M file; card type and launch are the
   owner's call (spec cost card).
5. Local mode (Squeak, 14 Dec): train a low-bit student (for example IQ1_S) against a higher-bit teacher (IQ3) on his
   own machines, possibly loaded across devices over Bob-Net (ggml RPC). Training through a GGUF quant needs either
   Lamplight ggml backward with frozen quantized weights, or a layer-local recipe (fit only the table rows so each
   layer's table term closes the gap between teacher and student activations, dumped by the engine). Asked Models to
   pick, through the coordinator. `--table-on-disk` already keeps the table off RAM.
6. Model 1b (freed non-Latin rows behind a gate at 0) needs Lamplight's second hash head and gate tensors, and Models'
   recipe. Asked through the coordinator.

## What failed

Nothing on a card yet. HF is blocked from the cloud container; the trace format was read through the built-in browser.
