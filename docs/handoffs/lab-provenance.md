# Handoff: Model provenance (pedigree) in the Lab's run lineage

Asked by the owner on 8 Dec 2026: the Lab's run lineage shows what our runs did to a model; it should also show where
a model came from before it reached us, because we often start from community-made or community-changed models
(fine-tunes, merges, abliterations, quantizations). Branch `claude/project-thread-5kcx7n`.

## What it does

- **`crates/brain/src/lab_provenance.rs`** (group `lab`). For every model a Lab run started from (the same parent the run
  lineage finds, now `lab_lineage::parent_path`):
  - **The model's own record, read locally.** A GGUF header's llama.cpp keys: `general.author`, `.organization`,
    `.quantized_by`, `.license` (`.name`, `.link`), the repo it was converted from (`general.source.huggingface.repository`,
    `.source.repo_url`, `.source.url`), its own repo (`general.repo_url`, `.url`), base models
    (`general.base_model.count` with `.{i}.name/.organization/.version/.repo_url`) and datasets. A safetensors folder:
    its `README.md` front matter (`base_model`, `base_model_relation`, `license`, `datasets`). Cached in
    `<lab>/provenance/<file>.file.json`, read again when the file's size or time changes.
  - **Model safety (PR 17's `model_safety.rs`).** The chat template and tool template go through `template_problem`
    and `template_notes`; every repo the file names goes through `blocked_uploader`.
  - **Hugging Face look-up, only when the person presses "Look up on Hugging Face".** `POST /api/lab/provenance/lookup
    {model, repo?}` reads `https://huggingface.co/api/models/<repo>` for the repo typed (or the one the file names),
    then each base it lists, nearest first: up to 6 generations and 12 cards. Each card gives author, commit (the
    repo's commit at look-up time, not necessarily the one downloaded), licence, gated, and bases with the relation
    (`cardData.base_model` + `base_model_relation`, else the hub's `base_model:<relation>:<repo>` tags). No key and no
    header is sent; the request holds only the public repo name. Blocked uploaders' repos are never asked about. A 429
    stops the walk (no retry). Saved in `<lab>/provenance/<file>.hub.json`.
  - Links nobody recorded stay empty and read "Unknown"; nothing is guessed from file names.
- **GET /api/lab/lineage** gains `models.<file name>`: `found`, `kind` (gguf/folder), `file` (the facts above),
  `safety`, `repoGuess`, `hub` (the saved look-up or null), `usedBy` (runs that started from it). Still a file read;
  no paths leave it.
- **Lab page, Steps and pipelines**: a "Model provenance" section under the Lesson ledger, one card per model (made
  by, quantized by, licence, converted from, base models, safety, Lab runs, Hugging Face ancestry, a repo box and the
  look-up button), and a "Came from" row in Compare under "Parent model". Code: `crates/pages/lab/src/tools/steps/provenance.rs`.
  Picture: project file `lab-lineage/lab-run-lineage-provenance.png`.

## Tested

- `cargo test --release -p lightsmith-brain --test lab_provenance --test lab_lineage` and `--lib lab_provenance`
- `cargo test --release -p lightsmith-page-lab --test learn steps_`
- Not yet checked in the running app. Not tried against the real Hugging Face API from here (the cloud machine
  can't reach huggingface.co); the card fields used are Hugging Face's documented ones.

## Open / next

- Models only count when a Lab run started from them. Make-a-brain jobs (`<lab>/runs.json`) and models on the Models
  page are not covered yet; the same `lab_provenance::models` could serve them.
- The GGUF reader keeps no array values, so `general.tags` and `general.languages` are not shown.
- The download record (`brain-files.json`) does not keep the repo and revision a file came from. Recording them in
  `shop.rs` at download time would make the first link exact instead of read from the file or typed.

## Code map

`crates/brain/src/MAP.md` (lab_provenance.rs, lab_lineage.rs rows), `crates/brain/tests/MAP.md` (lab_provenance.rs),
`crates/pages/lab/MAP.md` (Steps and pipelines table).
