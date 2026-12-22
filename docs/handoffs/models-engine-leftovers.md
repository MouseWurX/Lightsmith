# Handoff: models and engine leftovers in the Rust brain (slice 12)

Slice 12 of the Rust-brain-only plan: the model routes and engine choices that were still Node's.

## Places in the code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), section "Models and engine leftovers (slice 12)".
- `crates/brain/src/catalog_pages.rs`, `crates/brain/src/own_models.rs` (new routes, group `model-writes`).
- `crates/brain/src/shop.rs` (`hf_token`, `with_hf_key`, `dest`, `fetch_files`).
- `crates/brain/src/engine/hot.rs`, `crates/brain/src/engine/step_fit.rs` (new), `crates/brain/src/engine/args.rs`, `crates/brain/src/engine/server.rs`,
  `crates/brain/src/engine/mod.rs` (`start_beside`).
- `crates/brain/PORT.md` (engine row, the downloads notes, the write-route inventory).

## What changed

- Find more models: POST /api/catalog-find searches Hugging Face or ModelScope (Bob's catalog-find.js), only when the
  person presses Search.
- Add a model page: POST /api/catalog-added/look and /add read a page's .gguf files (one per quantization, a brain in
  parts or without a checksum explained and not offered) and save the picked ones in settings `catalogAdded`, pinned
  to the page's commit with size and sha256 (Bob's catalog-added.js). The catalogue already merged that list.
- Models of your own: POST /api/own-models/pick (the system's file picker: PowerShell, AppleScript, zenity or
  kdialog), /inspect, /api/own-models and /remove (Bob's own-models-routes.js). The file is never moved or deleted.
- Special downloads: a gated brain downloads with the saved HF_TOKEN sent to huggingface.co only; ACE-Step's
  checkpoints go into its own folder; a brain that comes only through Ollama fails on the list with Bob's words. The
  501 refusals for these are gone.
- Hot experts on the card (setting `hotExperts`, `hotExpertsGB`, `hotExpertsCopy`): Lamplight's expert cache on the
  command line, the Lab Calibrate profile's ranking in LLAMA_MOE_CACHE_RANKING when it was made on this very file,
  logbook lines for the choice and for what the engine did with the ranking. Lamplight's side was already built
  (patch 0016 and after).
- GUPPI fits his working memory to the card (setting `smallStepFit`): a step found before opens the brain at it; an
  unknown one loads with -lv 4 so the engine prints its buffer sizes; a load that ran out of card memory loads once
  more at a smaller step (or a halved chat memory at the floor); a load that came in short switches in place through
  POST /context on Lamplight 43 and newer, else the next load opens at it. Steps are kept in Bob's own file
  (`engine-care<tag>.json`, key `stepFit`), so a step Bob found carries over.
- The second brain beside a job goes on the graphics card when the card is under 80 % busy and has room for the
  brain, its chat memory and 1.5 GB spare (nvidia-smi), else the processor, with Bob's logbook line. It was always the
  processor before.

Deliberate differences from Bob: the new routes' own answers use plain wording ("this computer", "the list", no
"Bob"); the step-fit note names the model by its id, not by its job.

## How it was tested

- Unit tests: `catalog_pages.rs` (search addresses, hits, ModelScope pages, failures, pasted pages, quantization
  groups, entries, the look/add routes against a fake web), `own_models.rs` (pickers on each system with a fake
  computer, add and remove against a GGUF fixture), `shop.rs` (the key goes to huggingface.co only, ACE-Step's
  folder), `engine/hot.rs`, `engine/step_fit.rs`.
- `tests/engine_leftovers.rs`: the command line and environment for hot experts and step fit, the second brain's
  place. `tests/downloads.rs`: ACE-Step's checkpoints go on the list; set-up cards.
- `cargo test --workspace` (debug) in the cloud; the release verify runs in CI.

Not yet checked in the app. Needs real hardware: hot experts and step fit on npc or the laptop (a card that is short
of memory), the second brain on the card, a gated download with a real key, the file pickers on Windows and a Mac.
Unproven in our lab, as we have yet to test.

## Not done

- Reading the fit's plan while the engine starts and stopping before the weights load (step-fit.js fitPlanEarly).
  Here the brain loads first, then the step is fixed in place.
- Brains on built-in graphics (sharedGraphics) and Bob-Net spreading: still refused by name in `engine/args.rs`.
- /api/speed-test, /api/brain-place/*, /api/guppi-cal/* writes and /api/rent/*: other slices.

## Next step

A run on npc through the job queue with `hotExperts` and `smallStepFit` on, reading the logbook's engine lines.
