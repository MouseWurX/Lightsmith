# Handoff: train every expert on big MoE models (Lab gap 8, ask A5)

The owner's rule (7 Dec 2026): any model Lightsmith can run, the Lab must fully support, including training every
expert. Item 8 of the Lab gap list (Bob repo `app/model-lab/tutorials/gaps.md`, item 14 there) and ask A5 in
[between-projects.md](between-projects.md). Split agreed with the owner: Lightsmith builds the screens and jobs; the
Models project owns the training science and the Forge kit that runs on the rented card.

Not yet checked in the app. Changes to the Lab need the owner's review (AGENTS.md).

## What this adds

- **Forge > New Forge run > Train the whole model first.** Off by default. When ticked, the plan gets the Forge's
  `train_teacher` (its build 17 shape: name, nickname, hours, experts, epochs): the whole model is trained on every
  lesson before anything else and becomes the teacher. Three ways: **Every weight, every expert** (`full`),
  **Light (LoRA)** (`lora`), **Experts left alone** (`frozen`). With no models to make, the run is a teach-it run and
  "Add at least one brain to make" no longer blocks it.
- **Card sizing.** For `full`, the Lab sizes the run: billions of weights x bytes per weight x headroom, then the
  cheapest count of 80 GB or 141 GB cards on one machine (at most 8). Qwen3.6-35B-A3B: 35 x 6 x 1.2 = 252 GB, 2 x 141 GB
  cards, about $10 an hour. The size comes from the Hugging Face look-up (`paramsB`), else the biggest "<n>B" in the
  model's name. A model the Forge made (a cut) has no known size, so the Lab asks for a Hugging Face model instead of
  guessing. The numbers are Lightsmith's starting ones (6 bytes a weight: bf16 weights and gradients with 8-bit AdamW,
  as the Forge's README says for its full heal; 1.2 headroom). Unproven in our lab, as we have yet to test.
- **Which models the Forge can train.** A folded table on the Forge tab: every family Lightsmith names
  (`brain/data/train-families.json`, 25 families), each way shown as a dot plus "Trainable" or "Not yet trainable".
  No family is hidden; a model matching none shows under its own architecture name.
- **The start gate.** A saved plan with `train_teacher` can't start (the purchase card lists why) until the Forge's
  own `forge/train-support.json` marks the family for that way, and, when the run needs more than one card, says the
  Forge can rent several (`multiCard`). Saving always works and costs nothing.
- Hugging Face look-ups now also return `modelType` (config.json `model_type`), and the form sends `arch`,
  `modelType` and `paramsB` with a looked-up model so the brain can name the family and size the cards.
- The rung heal's **Full fine-tune** hint no longer says "Small models only" without saying why: it says the Forge
  fits it on one card and points to Train the whole model first for big models.

Plans without the box ticked are byte-for-byte what they were (parity goldens unchanged).

## For the Models project: `forge/train-support.json`

Lightsmith reads this file from the Forge folder (`<model-lab>/forge/train-support.json`). Until it exists, every
family is "Not yet trainable" and no whole-model plan starts. Shape:

```json
{
  "families": {
    "qwen3.5": { "lora": true, "frozen": true, "full": true, "note": "Qwen3.6-35B-A3B tested on 2 x H200, 8 Dec." }
  },
  "full": { "bytesPerParam": 6, "headroom": 1.2, "maxCards": 8, "multiCard": true }
}
```

- Family ids are the `id`s in `brain/data/train-families.json` (for example `qwen3.5`, `qwen3-moe`, `gpt-oss`,
  `deepseek`, `llama4`). A model of another architecture is `other:<architecture, lowercased>` and can be marked too;
  the table then lists it.
- `full` numbers replace Lightsmith's sizing numbers. `multiCard: true` means the Forge rents `cards` cards on one
  machine for a `full` run.
- The plan's `train_teacher` also carries `family`, `cards`, `card` ("80" or "141", forge-tables.json `rent.cards`),
  `memory_gb` and `gpus` (the rental service's names for that card). Today's Forge (`forge.mjs`) rents one card
  (`gpuCount: 1`) and ignores these; reading them is the Forge update.
- Never train facts: lessons teach skills and style, facts go through lookup (the owner's rule). The form says so.

## How it was tested

- `cargo test -p lightsmith-brain --lib lab_train`: families found from architecture, model type and name, and none
  hidden; sizes from names; card sizing (35B, 8B, 1T too big, the Forge's own numbers win); nothing ready until the
  Forge says so; the plan only when ticked; the start gate (no file, not marked, one card at a time, marked with
  multiCard); a Forge-made model is not sized by guess; `make_forge_plan` end to end with and without the box.
- `cargo test -p lightsmith-page-lab --test train`: the family list loads and draws, the box is off until ticked and
  then sends its answers, a looked-up model sends its size and kind.
- Pictures (fake brain, no window): `SHOTS=out cargo test --release -p lightsmith-page-lab --test train -- --ignored`.
- Full verify command from AGENTS.md: see the pull request.

## What is left

1. The owner checks it in the app (Lab > Forge).
2. The first rented whole-model run, started by the owner's press, is the test of the multi-card path (PR 83:
   forge.mjs rents `train_teacher.cards` cards; `heal.py --spread` lays the model over them). Unproven in our lab, as
   we have yet to test.
3. Runs larger than one machine (more than 8 cards, for example gpt-oss-120b or a 1T model) are refused until the Forge
   can spread a run over machines.
4. The local Fine-tuning page (Build > Fine-tuning) doesn't show the family table yet.
5. The Forge is Lightsmith's now (owner, 7 Dec); `model-lab/forge/train-support.json` is kept here. Models still says
   which training science fits a family.

## Code map

- `brain/src/lab_train.rs` (new), `brain/data/train-families.json` (new): listed in [brain/src/MAP.md](../../brain/src/MAP.md).
- `brain/src/forge.rs`: `make_forge_plan` (train box, teach-it runs), `forge_start_problems` (the gate), `post_plan`
  and `post_card` (the `train` block).
- `brain/src/lab_hf.rs`: `modelType`. `brain/src/lib.rs`: the route.
- `pages/lab/src/tools/forge.rs` (`families_table`), `pages/lab/src/tools/forge/form.rs` (`Train`, `train_ui`,
  `need_ui`), `pages/lab/src/tools/forge/source.rs` (sends arch, modelType, paramsB): listed in
  [pages/lab/MAP.md](../../pages/lab/MAP.md).
- Forge kit (PR 83): `model-lab/forge/forge.mjs` (`CARD_COUNT`, `PLAN_GPUS`), `model-lab/forge/pod/run.sh` (train_teacher heal call), `pod/heal.py` (`--spread`), `pod/lora.py` (`attach(spread=)`), `model-lab/forge/train-support.json`.
- Tests: `brain/src/lab_train.rs` (unit), `pages/lab/tests/train.rs`.
