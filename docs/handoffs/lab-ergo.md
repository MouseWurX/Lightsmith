# Handoff: Amazon Ergo in the Lab and the Forge

The Models project's ask (7 Dec 2026, for its "Wicked Ergo" build): the Lab must fully support any model Lamplight runs,
so add Ergo: load and convert, per-expert stats (activation counts and output similarity), expert merging, 0-bit expert
cuts with router masking, and a LoRA heal that trains every expert, on rented 8 x H200 machines. Models' numbers came on
8 Dec 2026 in Bob PR 474, `app/model-lab/specs/ergo/lab-numbers.md`, with a second ask: a frozen 4-bit expert path in
`lora.py` as the heal's fallback. Both are wired in (section "Models' numbers" below).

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

## Models' numbers (8 Dec 2026, Bob PR 474 lab-numbers.md)

Where each one lives. `brain/src/lab_ergo.rs` writes them into the plan (`plan.ergo`, `plan.score`, each rung's
`experts4`); `pod/run.sh` passes them to the steps. A plan can override any of them.

| Number | Plan field | Step |
|---|---|---|
| Heal room: weights x 1.2 + 6 GB a card | (Lab only) | `lab_ergo::heal_gb`, `heal4_gb`, `room_gb` |
| Similarity: 2,048 words a layer | `ergo.similar_words` | `count.py --similar` (`ergo.similarity` adds it up in chunks of 128) |
| Counting: 1,024 chunks of 2,048 words, 40% neutral text, same seed | `ergo.chunks`, `chunk_words`, `general_share` | `count.py --chunks --chunk-words --general-share` (`chunked()`); runs after the teacher pass, so the full Ergo's top-32 odds are saved once |
| LoRA ranks: experts 8, shared 32, attention 16; alpha 2x rank; lr 1e-4; 30 warm-up steps, cosine to 0 | `ergo.heal` | `heal.py --r 16 --r-shared 32 --r-experts 8 --lr 1e-4 --warmup 30 --lr-floor 0` |
| Router float32, bias frozen | (always) | `lora.py`, `ergo.load_4bit` |
| Layers 1, 2, 62, 63 keep the plan's highest keep count (changed 8 Dec from "whole") | `ergo.whole_layers`, `ergo.edge_keep` | `prune.py --whole-layers --edge-keep N --counts` (the layer's own list plus the best others by score) |
| Fold only at similarity >= 0.60, at most 3 into one kept expert, blend by REAP mass | `ergo.min_similar`, `max_folds`, `weigh`; `score: "mass"` | `fold.py --min-similar --max-folds --weigh mass` (`ergo_targets`: most alike pairs first; a dropped expert with no kept one above the line is a plain cut) |
| Merge groups written to a report | (always) | `fold.py --report` -> `<rung>/fold-groups.json` (layer, kept, folded in, similarity), sent home |

**The heal for wide cuts.** A 0-bit cut's files hold as many slots in every layer as its widest layer keeps (the
spare ones zero and masked). Models first kept the edge layers whole, which made every cut hold all 256 slots and no
BF16 heal could fit; on 8 Dec they changed the rule so the edge layers keep the plan's highest keep count. So a plan
whose highest keep fits a BF16 heal (about 101 experts a layer on 8 x 141 GB, `lab_ergo::heal_max_keep`) heals in BF16;
a wider plan sets `experts4` on its rungs. Models' default for those is a scale heal on the squeezed (GGUF) file, which
needs an Ergo GGUF the pod's llama.cpp (b11669) can't make yet (item 7 below). Until then they heal with the fallback:

- `ergo.load_4bit` reads the cut straight from its files into an empty model and packs each routed expert to 4 bits as
  it is read (Lightsmith's own format: 4-bit codes, one BF16 scale per 64 inputs, QLoRA-style). Masked slots are not
  stored. Nothing is ever whole in BF16. The router stays float32.
- `lora.py` puts the expert LoRA beside the frozen 4-bit experts (each used expert is unpacked in turn); the shared
  expert, attention and router train as before.
- `ergo.save_healed` writes the model in the release's own layout: each expert is its ORIGINAL BF16 weight plus its
  LoRA change (never the 4-bit copy), streamed shard by shard.
- Size: the 4-bit experts of all 256 slots, the rest in BF16, x 1.2, plus the expert LoRA and its optimiser: about
  800 GB, inside 8 x (141 - 6) GB. `lab_ergo::heal4_gb`.
- Drive: the release (2.2 TB), a cut (up to 2.2 TB) and the healed copy (up to 2.2 TB) can be on the drive at once,
  so the plan asks for a 7,000 GB drive (Models: about $16 a day on RunPod network volume pricing, check on the day). Whether RunPod gives an 8 x H200 machine that much is not checked.

## How it was tested

- `python3 model-lab/forge/pod/selftest_ergo.py` (transformers 5.27.0, CPU, under a minute): 50 of 50 (the edge
  layers' keep count: own list plus the most picked others; refused without counts). 8 Dec added:
  the merge rule (pairs settled most alike first, a full expert sends the next to its next best, below the line is a
  plain cut, the report), `--whole-layers` (answers as the uncut model with only the other layers masked; refused
  without `--mask`), chunked counting text, and the 4-bit path: pack round trip; `load_4bit` holds no BF16 experts and
  stores 8, 6 and 4 slots for a cut keeping 8, 6 and 4; it answers exactly as the stock model whose experts were
  rounded to 4 bits (float32), before and after the LoRA goes on; ranks 16/32/8 with alpha twice the rank; the 4-bit
  buffers don't train; a step lowers the loss; the saved experts equal the original BF16 plus the LoRA change; the mask
  is kept; in BF16 the router stays float32. The key rule from 7 Dec:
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
3. Models' numbers are in (8 Dec). Still open with Models: the scale heal on the squeezed file (their default above
   about 105 experts) waits on an Ergo GGUF export; the export tag is Lamplight's pick (upstream llama.cpp PR 33735 adds
   per-layer expert counts). Until then rungs whose plan keeps more than a BF16 heal fits use the 4-bit fallback. The 4-bit heal has only run on the tiny
   stand-in: its speed on the real model (each used expert unpacked per step) is unknown.
4. Ergo's MXFP4 release can be cut (`prune.py` slices packed tensors expert-first) but not counted, merged or healed
   here; transformers reads only BF16. A heal of the whole uncut Ergo needs more than one machine.
5. Lab GGUF: uneven (masked) cuts and folds of Ergo files on this computer are not built; the Forge does both.
6. Depends on PR 83 (multi-card renting, `heal.py --spread`); this branch is built on it, so merge PR 83 first.
7. Turning the healed Ergo into a GGUF: the pod builds llama.cpp `b11669` by default (`pod/llama-tools.sh`), which is
   older than llama.cpp's `ergo` arch (added early December 2026; the exact first tag is not checked). An Ergo run needs
   a newer tag there, or Lamplight's own converter, before its export step can work.

## From Lamplight (8 Dec 2026), for when Ergo restarts

Recorded only; nothing built from it yet (Ergo is parked until Models' WickBook results).

- The `ergo` arch is in Lamplight PR 85 (patch 0312). It goes into the release after Lamplight 50 once its card check
  passes. The real-size file is not yet card-tested.
- How the Forge should write a cut Ergo for export: store only the kept experts per layer, in kept order (`up_proj`,
  `down_proj`, `expert_output_norm.scale`, the `gate_kernel` columns, `router_bias`). Optionally add
  `num_experts_per_layer` to config.json (one per layer, 0 for the dense layer); otherwise counts come from the
  tensors. Convert with `--outtype bf16`. Today `prune.py --mask` pads every layer instead, so the export step would
  first drop the masked spare slots.
- Round trip: bit for bit except the merged residual gates (within 2.5e-6). For exact gates, keep each layer's
  `post_*_norm` and `post_*_residual.scale` next to the GGUF (about 8 MB for the 1.1T). Inverse mapping: Lamplight
  `TRAINABLE-ARCH-MAP.md`, section "Ergo".
- Stock transformers can't load a cut checkpoint with uneven layers. To train one, pad each layer to the largest count
  with never-picked experts (router_bias -1e4): same odds, checked by Lamplight. This is what `prune.py --mask` does.
- This makes Models' default heal for wide cuts (scale heal on the squeezed file) possible once the release ships; the
  4-bit fallback stays until then.

## Code map

- `model-lab/MAP.md` (pod `ergo.py`, `selftest_ergo.py`), `brain/src/MAP.md` (`lab_ergo.rs`), `brain/tests/MAP.md`
  (`lab_ergo.rs`), `pages/lab/MAP.md` (`tests/ergo.rs`).
