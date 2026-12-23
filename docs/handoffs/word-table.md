# Word-table training (handoffs issues 52 and 65)

Models' spec: Bob draft PR 490, `app/model-lab/specs/word-table-train.md` and `.json` (13 Dec 2026). Model 1 trains only
Qwen 4's word-pair table (`per_layer_token_embd`, 160M rows x 128): the rows the lessons read change, every other weight
stays frozen, and the trained table goes into the stock GGUF, so the stock file is the exact way back. The recipe is
Models'; Lightsmith builds the tooling.

## Where it lives (code map)

| Piece | Code | Map |
|---|---|---|
| 1. Training: frozen FP8 backbone, sparse row updates, table in CPU RAM (or on disk) | `model-lab/forge/pod/table_train.py` | [model-lab/MAP.md](../../forge/MAP.md) |
| 2. Trace import, tool-name map, teacher data switch (D4 a warning) | `model-lab/forge/pod/table_lessons.py`, `table-tools.json` | same |
| 3. One tensor into an existing GGUF, the rest byte for byte | `model-lab/forge/pod/gguf_swap.py` | same |
| 4. Held-out jobs, stock against trained, bad-tool-call rate | `crates/brain/src/lab_table.rs` `compare`, POST /api/lab/wordtable/compare | [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md) |
| Lab job "Train word table" (Make a brain card, run kind `wordtable`) | `crates/brain/src/lab_table.rs`, `crates/pages/lab/src/tools/build/wordtable.rs` | brain and [crates/pages/lab/MAP.md](../../crates/pages/lab/MAP.md) |
| Recipe | `crates/brain/specs/word-table-train.json` (Models' file, `ready: true`, program `table_train.py`) | [docs/lab-recipes.md](../lab-recipes.md) |
| Model 1b on this machine: Latin mask, freed rows, ple2 slots, dumps, fit, gate sweep | `model-lab/forge/pod/table_1b.py`, `ple2_fit.py`, `gguf_add.py`, `selftest_table_1b.py` | model-lab |
| Model 1b recipe | `crates/brain/specs/word-table-1b.json` (Models' file from Bob PR 490; our copy: program `table_1b.py`, `ready`, `card: true`) | brain |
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

## Where it stands (model 1, 14 Dec 2026)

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
5. Model 1b is built (below). Local model 1 (training through a GGUF quant with a backward pass) is not: Models picked
   the layer-local fit, which is model 1b.

## Model 1b on this machine (handoffs issue 65, 15 Dec 2026)

Models' recipe: Bob PR 490 `word-table-1b.json` and spec section "Model 1b". Engine: Lamplight 0331 (second hash head,
PR 128, in lamplight-next at 31d8cc2), 0332 (act-dump `--act-at in`, PR 129, 72b5e32) and 0305 (row count, LLAMA_TABLE_COUNT). Facts used:
`/mnt/project-files/word-table/ple2-facts.md` in the project files (keys, tensors, slot formula, tool formats).

How it runs: Make a brain, Train word table, Runs on "This machine". Student (low-bit GGUF), teacher (same model at
more bits), count text (200 MB or more of Latin, code and math), lessons or traces, optional teacher engine options
(`--rpc host:port` for Bob-Net; they reach the teacher alone). It needs `llama-act-dump` and `llama-perplexity` in the
Lab's engine folder. `table_1b.py` then:

1. builds the Latin token mask from the vocab (byte-level BPE decoded; control tokens and EOS are 0);
2. counts rows over the count text (LLAMA_TABLE_COUNT); rows read 0 times are free, shared out over `--heads` (2)
   heads, each slot its own freed row (`ple2_rows`); multipliers are fixed odd 64-bit numbers from `--seed`;
3. writes `<work>/student-ple2.gguf`: the student plus the ple2 keys (uint32 n_heads, ngram_size; uint64 arrays
   layer_multipliers, head_slots) and tensors (rows I32, mask I8, per PLE layer proj F32 zeros and gate F32 zeros),
   freed rows zeroed; checks every old tensor kept its bytes;
4. checks the free bar: KLD of that file against the student on held-back lesson text must be at most 0.02;
5. per block of PLE layers, dumps teacher and student streams entering each PLE layer and the PLE layer before it
   (`--act-at in`: layer_inp, the hyper-connection mean before the PLE and ple2 add, n_embd F16), in 64K-token
   chunks; gap G_l = teacher less student; target at PLE layer l = G_l - G_prev (the PLE layer before), the first
   PLE layer all of G_l (Models, handoffs issue 65 comment, 15 Dec); ridge fit
   (`ple2_fit.py`, rows and projections alternately, `--rounds`); writes rows (at the table's own type), projections
   and gates 1 into the fit file in place, so the next block's student dump includes the fixes;
6. sweeps the gate over `--alphas` by KLD to the teacher on held-back lessons; checks plain text (the count text's last
   2 MB) does not drift further from the teacher; writes `<Lab models>/wordtable/<name>/<student>-taught.gguf`.

Layers (15 Dec, from the first npc run): the GSQ-RCO Qwen 4 35B has ONE PLE layer (`qwen4exp.ple.layers = [1]`,
block_count 41 with the MTP block 40). Models and Lamplight answered with `qwen4exp.ple2.layers` (uint32 array, 0-based;
Lamplight 0333, PR 130, 2195eae): ple2 has its own layer list, rows looked up once and shared, a proj and gate per
listed layer. `--ple2-layers auto` (the default) writes layers 1 up, but the MTP block (1-39 on the 35B). Needs an engine
at or after 2195eae. `--counts` takes row counts made in earlier jobs (slices of the count text, summed), since one
count over 260 MB takes hours on the 35B.

Own table (16 Dec): hiding word-table rows proved costly on the 35B (npc, 2195eae, 260 MB count text: all 86M unread
rows 0.179 KLD, a random 2M 0.050, 600K 0.033; the ple2 file at gate 0 added nothing beyond the hidden rows, checked
with LLAMA_TABLE_KEEP). Models (spec section 1c) then gave ple2 a table of its own: `ple2_table.weight`, {width,
slots} in ggml order, any type (Lamplight 0334, PR 131, 77ce0f4); the slot indexes it directly and nothing is hidden,
so gate 0 is exactly the student and there is no free bar. `--table own` writes it at `--table-type`
(Q8_0), `--slots` per head (1M default: 2 heads x 1M x 128 at Q8_0 is about 0.27 GB). `--table freed` keeps the first
plan, now measured on held lessons and plain text and gated on the worse. Own needs an engine at or after 77ce0f4.

Judging (16 Dec, Squeak's rule via Models): KLD never judges a result; only the 65 held-out jobs do (only worse answers
count). The program logs drift to the teacher (judging half of the held-back lessons, and 100 KB of plain text); the
gate is picked on the other half. `--free-bar 0` (the recipe's value) logs the freed-row cost and never stops. The
4-arm held-out run (IQ1_S and IQ3_XXS, with and without the never-read rows hidden) needs a Windows held-out lane on
npc (Bob PR 452's pick-jobs.sh is Linux only); the runner thread is writing it in its work folder.

Freed rows again (17 Dec): the held-out check answered whether hiding costs answers. Teacher IQ3_XXS, 3 rounds, the
same 177 jobs (6 LibreOffice office jobs a round not run), effort low per request (this Qwen 4 template has only
xhigh, high, low and off; no effort means high), 258K context shared by 2 slots: stock 46/46/49, with the 86M
never-read rows hidden (LLAMA_TABLE_KEEP) 46/47/50. By set over 3 rounds: web 28 vs 28, mail 58 vs 64, office 23 vs 22,
repo 32 vs 29. Models (handoffs 65, 17 Dec) made freed rows the default again: spec `--table freed --slots 0` (every
never-read row), and the program defaults match. Own table stays as `--table own`. The IQ1_S student stock scored 0
(web 0/11, mail 0/25 run; no answer, no tool) at effort low: that is the floor 1b is judged against.

Test method (17 Dec, Models; Bob PR 490 word-table-train.md "Test method"): the gate is picked by passes on a separate
dev set of 20 jobs (new seeds, same writers as the 65), never by KLD and never on the 65. `table_1b.py --pick-by jobs
--dev-jobs FILE --alphas 0,0.5,1` runs the dev jobs at each scale through `--jobs-cmd` (or `LAB_JOBS_CMD`), a command
with `{model}`, `{jobs}` and `{out}` that writes `{"passed": n, "run": m}` (or `{"jobs": [{"pass": true}...]}`); ties go
to the smaller scale; each scale's result is saved in the state, so a later queue job goes on. `--held-out-jobs FILE`
(or `LAB_HELD_OUT_JOBS`) stops the run if a dev job is also a held-out job (hash of the job's JSON, keys sorted). The
Lab form has a new setting kind, `path` ("Tuning jobs"). Not built yet: an in-app jobs command (the Lab's held-out
runner as `LAB_JOBS_CMD`); on npc the runner's run-set.ps1 lane serves it. Student is IQ2_XXS from now on (Squeak and
Models, 17 Dec: IQ1_S gives almost no answers); on npc it is a requant of the abliterated IQ3_XXS (SC117 weights, ISTA
word table), not a GSQ-RCO quant from BF16.

Run 10 fixes (18 Dec): job 1 hit the 115-min stop inside block 1 (the file write, freed-row cost and stock bases came
first), and every later job crashed on resume because the block cache held fitter row numbers from a fitter that was
never saved. The cache now keeps global slot ids (mapped to rows as it is read) and is written whole, then renamed,
so a later job goes on inside a block from the chunks already dumped. The job's peak working set (20.8 GB in python
while measuring) came from GGUFReader memory maps of the 33 GB student staying alive: gguf_add now copies tensors from
the file in 64 MB pieces and the readers are freed at once. Unproven on npc until run 10 job 2 logs its peak.

Going on across jobs (16 Dec): one block of about 10 layers takes about 70 min on npc (dumps included, 200K tokens), so a
run spans several queue jobs. The program saves `<work>/state.json` and `state.npz` after the stock drift and after each
block; run it again with the same arguments (keep the work folder and `student-ple2.gguf`) and it goes on from there.
Changing any fit argument starts over. Run 7c (250K slots, block 1 only): 21% of the block's gap closed in-sample.

First npc runs (15 Dec, lamplight-next 72b5e32, student IQ1_S made from the IQ3_XXS teacher with hc_/nextn/blk.40 kept
at bf16/q8_0 and the table at q8_0): engine loads the ple2 file; with 15 MB of count text, dropping 143.6M freed rows
(90%) costs 0.156 KLD, over the 0.02 bar. Reports in project files word-table-1b/results/.

Readings of ours, to confirm with Models or Lamplight (unproven in our lab, as we have yet to test):
- Settled 15 Dec: Models gave the target (above) and Lamplight 0332 gave the stream (`--act-at in`). The program still
  averages a dump wider than n_embd (the hyper-connection streams side by side), in case one comes that way.
- Rows feed every PLE layer, so a later block's row solve is pulled toward the earlier blocks' rows (the row ridge
  anchors to them instead of 0).
- A block's targets are kept on disk (f16) when they fit in `--cache-gb` (64); otherwise each pass reads the dumps
  again, which is slower but uses no disk. 2M tokens x 12 layers x n_embd 2048 is about 90 GB, over the default.
- Held-out jobs and writing speed are not judged by the program; the card's compare does the jobs.

Tested: `python3 selftest_table_1b.py` (CPU, tiny qwen4exp-shaped GGUF and a fake engine: mask, slot formula,
key and tensor types and shapes, untouched rows and tensors, free bar, fit closes the gap, both cache modes);
`cargo test -p lightsmith-brain lab_table`, `cargo test -p lightsmith-page-lab --test wordtable`. Not run on a real
model or the engine yet. Next: a first run on npc through the npc job queue (the runner thread builds lamplight-next
72b5e32 there from the branch), then the file to Lamplight for a card test.

## What failed

Nothing on a card yet. HF is blocked from the cloud container; the trace format was read through the built-in browser.
