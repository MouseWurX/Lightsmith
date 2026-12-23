# Handoff: the Forge in Lightsmith, its four ways, and the rental watchdog

Item 12 of the Lab gap list (Models project, 7 December): the Forge ways Bob left "not ready" (fold experts, blend two
models, stitch models in as experts, teach a model to need fewer experts), and the rental watchdog on Forge runs started
from the app. The owner, the same night: the Forge is an application, so it is Lightsmith's (its run scripts and the
rental plumbing too); Models only sends the model science. Rentals go through our own tools, never side scripts.

## Where it stands

- The Forge is in `model-lab/`, copied from Bob's `app/model-lab` (ca88d26) and changed only as below.
- The Lab starts and stops Forge runs itself (POST /api/lab/forge/start, /stop in Rust), so no Bob is needed.
- Every rental loads the watchdog (stall stop after 15 minutes of no real progress; downloads of new models stop under
  20 MB/s). The watcher brings its files home, and the Forge run card shows them.
- Fold works as it did in Bob. Blend, stitch and fewer experts are fully plumbed (form, plan, run.sh stages, downloads,
  reports, purchase card gate). Each one's science is one script from Models (ask G12 in
  [between-projects.md](between-projects.md); contract in `model-lab/forge/pod/WAYS.md`). The Lab turns a way on as
  soon as its script is there.
- Checked: unit and page tests, parity homes, `kit-common/test-watchdog.sh` (24 checks) plus a Forge-mode stall case,
  `bash -n` and `node --check` on the changed scripts. Not yet run on a rented GPU (that needs the owner's press on a
  purchase card) and not yet checked in the app. Every way is unproven in our lab, as we have yet to test.

## What changed

| Part | Where | What |
|---|---|---|
| The Forge | `model-lab/` | Bob's forge/, kit-common/, never-gate.mjs, lesson-ledger.mjs. Left out: aifeui-bundle.mjs and fnri-remote.mjs (they import Bob's app code), import-lessons.mjs (so plans with Hugging Face lessons stay refused, as the card already says). |
| Start and stop | `crates/brain/src/forge_run.rs` | The purchase card's checks again, then `node model-lab/forge/forge.mjs --plan <saved plan>` on its own (it keeps watching if Lightsmith closes) with "yes" as the owner's go; the process id goes in forge-live.json. Stop ends it and runs `forge.mjs --kill <this run's pod>`. The rental key goes to the Forge in its environment, never read out. Needs Node.js on the computer. |
| Live view | `crates/brain/src/forge.rs` `forge_live` | A run is "running" while its process is (kill 0 on Mac and Linux, OpenProcess on Windows). |
| Watchdog | `kit-common/safety.sh` `kc_watch_start`, `pod/run.sh` | The stall watchdog and download floor without the live mirror (the Forge has its own caps and downloads). A stop marks the run failed, so the watcher fetches what is there and deletes the GPU; the pod also deletes itself after the grace if the PC never answers. Teacher and general-text downloads go through `kc_download` unless already on the drive. |
| Watchdog files | `forge/forge.mjs` `fetchSafety` | safety.log, download-rate.log, STOPPED.txt, DOWNLOAD-SLOW.txt to `out/forge/safety/<run>-<rental start>/`; `latest.txt` names the folder. Nothing is deleted. |
| Run card | GET /api/lab/forge/watchdog, `crates/pages/lab/src/tools/forge.rs` | What it stops for, the last download rate, why it stopped a run. "Not watched yet" when there are no files. |
| Ways | `crates/brain/src/forge_ways.rs`, `crates/pages/lab/src/tools/forge/form.rs`, `pod/run.sh`, `pod/WAYS.md` | Fold switch per model; "More ways to make a model" (blend, stitch, fewer) off until ticked. run.sh: stitch before the first rung (that model is stitched, not cut), fewer after the cut, blend after the heal. |

## Next steps

1. Models: the three scripts (G12). Nothing else is needed to turn the ways on.
2. Owner: try the form, the purchase card and the run card in the app. The first real rental after this proves the
   watchdog; keep it a short canary (Bob's model-lab AGENTS.md section 3).
3. Gap item 8 (train every expert) builds multi-card renting on this branch's `model-lab/`. Lab runs list: a Forge run
   started here writes no run record yet (Bob's did, through startRun); the run comparison thread may want one.
4. Known from Bob's kit (not this change): `forge/pod/selftest_training.py` fails 15 heal checks on CPU ("BFloat16 != float"), seen by the gap item 8 thread with torch 2.15 and transformers 5.26.
5. The release thread must ship `model-lab/` beside the program (the Lab looks for `<program dir>/model-lab`).

## Code map

- [model-lab/MAP.md](../../forge/MAP.md) (new): the Forge.
- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `forge_run.rs` (new), `forge_ways.rs` (new), `forge.rs`.
- `crates/pages/lab/src/tools/forge.rs`, `crates/pages/lab/src/tools/forge/form.rs`; tests in `crates/pages/lab/tests/forge.rs`.
