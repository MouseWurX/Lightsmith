# Handoff: Amazon Ergo in the Lab and the Forge

The Models project's ask (7 Dec 2026, for its "Wicked Ergo" build): the Lab must fully support any model Lamplight runs,
so add Ergo: load and convert, per-expert stats (activation counts and output similarity), expert merging, 0-bit expert
cuts with router masking, and a LoRA heal that trains every expert, on rented 8 x H200 machines. Models' own spec is to
land in Bob `app/model-lab/specs/ergo/`; it was not there when this was built, so the numbers below are Lightsmith's.

Not yet checked in the app. Never run on the real model or a rented card: every check below is on a tiny stand-in.

## Ergo, as the code sees it

Amazon Ergo 1.1T-A55B: 64 layers (the first dense), 256 experts a layer with 8 picked per word plus 1 shared expert, a
sigmoid router with a per-expert bias that steers the pick only, ReLU squared experts with no gate part, an RMS norm and
scale after each expert, sliding-window attention (512 words) with every fourth layer global and position-free (NoPE).
Sources: transformers 5.27 `models/ergo/modeling_ergo.py` (and its weight renaming in `conversion_mapping.py`), llama.cpp
`src/models/ergo.cpp` (arch `ergo`, tensor `blk.N.ffn_post_exp_norm.weight [width, experts]`). Layout notes for the pod:
`model-lab/forge/pod/ergo.py`.

Sizes worked from the config: 1,105B weights in all, about 57B picked per word; each expert of each layer is 67M
weights; everything but the routed experts is about 23B. BF16 release 2.2 TB; MXFP4 release 626 GB.

## What this adds

**Forge (on the rented machine, `model-lab/forge/pod/`)**

- `family.py`: Ergo is a family; loads `Amazon-FMR/Ergo-bf16` (transformers can't count or train on the MXFP4
  release, so that release is refused with the reason). `load_for` / `spread_memory` lay a model over every card,
  with the rest in the processor's memory when asked.
- Stats: `count.py --similar N` keeps N words a layer as they reach the experts (reservoir sample) and runs every
  expert on them: `similar` in the counts JSON lists each expert's 8 most alike outputs, `<counts>.similar.pt` holds the
  full tables. Picks and REAP scores (`--reap`) now measure Ergo's experts too (`reap.py`).
- Cuts: `prune.py` cuts Ergo's own on-disk layout (router `gate_kernel` is expert-last and cut by column). `--mask` is
  the 0-bit cut: layers may keep different numbers; the file holds as many slots as the layer that keeps the most and
  spare slots are zeros, masked in the router (bias -10000, never picked). `--mask-only` cuts nothing and only masks,
  linking the unchanged files, to try a cut cheaply.
- Merging: `fold.py` folds Ergo (up, down, norm scale and router column blended; the kept expert's bias stays).
  `--similar <counts>.similar.pt` matches each dropped expert to the kept one with the most alike output.
- Heal: `lora.py` puts LoRA on every expert (`ErgoExpertsLoRA`), the shared expert and attention; the router trains in
  float32 and its bias, a buffer, never does, so a mask holds through the heal. `heal.py --spread` (from PR 83) now
  also spreads a LoRA heal (weights may take 75% of each card).
- `run.sh`: an Ergo teacher installs transformers 5.27.0, adds `--spread` to the teacher, counting and heal steps,
  `--cpu-gb` (80% of free memory) to the teacher and counting, `--mask` to every Ergo cut, `--similar` to counting and
  fold. A plan with `ergo.stats` and no rungs is a measuring run: picks, REAP and similarity on the whole model, sent
  home as `counts-teacher.json` and its `.similar.pt`.
- `forge.mjs`: a plan with `ergo` rents `plan.cards` (8) cards on one machine for the whole run.
- `train-support.json`: Ergo marked for LoRA and frozen-expert heals, not for every weight.

**Lab (`brain/`, `pages/lab/`)**

- `lab_ergo.rs`: a Forge plan whose model is Ergo gets `ergo`, `cards: 8`, `gpus: ["NVIDIA H200"]`, `disk_gb: 4000`.
  Each rung's heal must fit 8 x 141 GB: BF16 weights x 1.2, so a cut keeping about 105 experts a layer or fewer. More
  is a problem on the plan, with the number. Training the whole Ergo before a cut is refused (2.2 TB).
- Form: an "Amazon Ergo" card shows only when the model to start from is Ergo: the cards, the price an hour, the
  biggest cut a heal fits, and "Measure the experts only" (off until ticked).
- Purchase card: "Ergo: 8 cards of 141 GB on one machine, about $40 an hour". Renting is still only the owner's press.
- `train-families.json`: family `ergo`.
- GGUF on this computer: `ffn_post_exp_norm.weight` is an expert tensor, so a Lab cut of an Ergo GGUF slices it with
  the experts. Folding an Ergo GGUF here is refused with a pointer to the Forge (the Lab's fold expects a gate part).

## How it was tested

- `python3 model-lab/forge/pod/selftest_ergo.py` (transformers 5.27.0, CPU, under a minute): 29 of 29. The key rule:
  a cut, a 0-bit uneven cut and a mask-only copy each answer exactly as the uncut model with the same experts masked.
  Also REAP mass against a hand sum, similarity (diagonal 1, symmetric, a copy is 1), fold of an exact copy changes
  nothing, LoRA'd model equals stock before training (slow and fast expert paths), a step lowers the loss, masked
  experts are never picked while training, folding the LoRA in agrees, save and reload agree, the mask survives.
- `selftest_training.py` (Qwen, transformers 5.22.1 as the pod pins): 72 of 72 before and after these changes.
  `selftest_gptoss.py` was not run: it needs Bob's `src/templates/gpt-oss.jinja`, which this repo lacks.
- `cargo test -p lightsmith-brain --test lab_ergo` (GGUF cut and fold refusal), `--lib lab_ergo` (sizes, plan fields,
  heal fit, measuring run, MXFP4 refusal), `cargo test -p lightsmith-page-lab --test ergo` (the card and purchase line).
- Full verify command from AGENTS.md: see the pull request.

## What is left

1. The owner checks the Forge form in the app with an Ergo model looked up (Lab > Forge).
2. Nothing has run on real Ergo weights or a rented card. First real step, when the owner presses it: a measuring run
   (about 2.2 TB download; the counting pass over 600 lessons partly in processor memory, speed unknown).
3. Models' spec (Bob `app/model-lab/specs/ergo/`): replace Lightsmith's numbers (headroom 1.2, 256 similarity words,
   600 lessons, LoRA ranks) and say how merge groups should be picked when it differs from "most alike output".
4. Ergo's MXFP4 release can be cut (`prune.py` slices packed tensors expert-first) but not counted, merged or healed
   here; transformers reads only BF16. A heal of the whole uncut Ergo needs more than one machine.
5. Lab GGUF: uneven (masked) cuts and folds of Ergo files on this computer are not built; the Forge does both.
6. Depends on PR 83 (multi-card renting, `heal.py --spread`); this branch is built on it, so merge PR 83 first.
7. Turning the healed Ergo into a GGUF: the pod builds llama.cpp `b11669` by default (`pod/llama-tools.sh`), which is
   older than llama.cpp's `ergo` arch (added early December 2026; the exact first tag is not checked). An Ergo run needs
   a newer tag there, or Lamplight's own converter, before its export step can work.

## Code map

- `model-lab/MAP.md` (pod `ergo.py`, `selftest_ergo.py`), `brain/src/MAP.md` (`lab_ergo.rs`), `brain/tests/MAP.md`
  (`lab_ergo.rs`), `pages/lab/MAP.md` (`tests/ergo.rs`).
