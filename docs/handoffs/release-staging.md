# Handoff: Release staging (model cards, pedigree inside files, version folders, split parts)

Asked by the owner on 8 Dec 2026 in the provenance thread, after PR 113. Hugging Face's family tree is set once per
repo, so a repo holding several kinds of file gives them all the same parent. The owner's answer, settled in the
thread: no zips (they break Hugging Face, LM Studio and engines); one folder per version, each with its own README;
the pedigree written inside each file; each version one file when possible, else standard split parts cut on clear
lines, with the README saying what each part holds; cards in the style of Unsloth's (recommended settings,
ready-to-run command), plus the engine and kernel needs and the engines that run that quant. Uploading stays with
whoever publishes (the Models project, or the Lab's Publish step). Branch `claude/project-thread-5kcx7n`.

## What it does

- **`brain/src/lab_stage.rs`**, `GET/POST /api/lab/stage` (group `lab`, POST local only). For the Lab models picked:
  - Writes `<Lab models>/stage/<release>/<VERSION>/` per model (folder named by file type, such as `Q4_K_M`), with the
    model file written again (the original is only read), `README.md` per version, the top `README.md` (Hugging Face
    card: `license`, `base_model`, `base_model_relation: quantized` when every version is a quant, `tags: gguf`) and
    `SHA256SUMS`. A release name already staged is refused, never overwritten; a failed job removes its folder.
  - Pedigree inside the file: `general.repo_url` (the repo typed), `general.quantized_by` (Prepared by, for quants),
    `general.base_model.count/.0.name/.0.repo_url` when the file names none and its source repo is known,
    `lightsmith.lab.made_from` for models made in the Lab. Keys the file had stay as they were.
  - Over `SPLIT_OVER` (200 GB, Hugging Face's recommended file size; its hard limit is 500 GB) a version is written as
    llama.cpp split parts (`-00001-of-0000N.gguf`, keys `split.no`, `split.count`, `split.tensors.count`; all settings
    in part 1): the word table alone, then whole layers packed up to the limit, then the output layer and small pieces.
  - Version card sections: Files (holds, runs from, size, SHA-256), Pedigree (file facts and the saved Hugging Face
    ancestry from lab_provenance.rs), How it was quantized (file type, every tensor type with counts, importance
    matrix), Recommended settings (trained context, chat template, the person's lines, a llama.cpp command), What it
    needs to run, Engines, Benchmarks (the Lab's ladder rung for that exact file: speed, Lab test score, perplexity,
    KLD, same top word, with the graphics memory size; else "Not measured on our hardware yet"; plus a link to the
    makers' card).
- **`brain/data/engine-support.json`**: engines and which types they define. llama.cpp b12359 and Lamplight
  lamplight-50b12359 are "shipped" (the builds Lightsmith ships). LM Studio and Ollama are "unknown" and print as
  "Unproven in our lab, as we have yet to test". Per-type exceptions (`types.entries`) are empty: add a row with a
  source when a type needs more than the shipped build (for example a Lamplight-only type). A tensor type Lightsmith
  can't name is never claimed.
- **Lab page, Release staging** (`pages/lab/src/tools/stage.rs`, group Make): pick models, release name, Hugging Face
  repo, Prepared by, Recommended settings; Stage release; staged releases with versions, parts and both cards.
  Picture: project file `lab-lineage/release-staging.png`.

## Tested

- `cargo test --release -p lightsmith-brain --test lab_stage` and `--lib lab_stage`: a tiny real GGUF staged as one
  file and as three split parts; every tensor's bytes match the source; split keys; stamped keys; card sections;
  SHA256SUMS matches; no overwrite; bad requests refused.
- `cargo test --release -p lightsmith-page-lab --test stage`.
- Not yet checked in the running app. Split parts not yet loaded by a real llama.cpp: the layout follows
  llama.cpp's gguf-split format, unproven in our lab, as we have yet to test. Needs a device run (ask the
  coordinator: "Run device steps on npc and laptop" is the only device runner).
- The free-space check reads the real drive in the route (tests pass a home whose drive has room).

## Open / next

1. Lightsmith's downloader (`shop.rs`) should fetch a version folder's README.md with its files, and keep repo, file
   and revision in `brain-files.json`.
2. Fill `engine-support.json` rows for LM Studio and Ollama with sources, and per-type kernel notes per backend.
3. Stamp the pedigree when the Lab makes a file (merge, cut, quantize via `--override-kv`), not only at staging.
4. Hook the protocol's planned "Release staging" step (`rest-tables.json`, script hf-stage.mjs) to this tool.
5. A speed table for "similar models on our hardware" needs stored speed records; today only ladder rungs are kept.

## Code map

`brain/src/MAP.md` (lab_stage.rs), `brain/tests/MAP.md` (lab_stage.rs), `pages/lab/MAP.md` (Release staging row),
`CODEMAP.md` (this handoff).
