# model-lab: code map

The Forge, Lightsmith's runner for rented-GPU model making. Overview: [README.md](README.md). Handoff:
[docs/handoffs/forge-ways.md](../docs/handoffs/forge-ways.md).

| Path | What it holds |
|---|---|
| `forge/forge.mjs` | The PC side: rents one GPU (RunPod), uploads the plan, lessons and scripts, watches the run every minute, downloads the models and the watchdog's files (out/forge/safety/), deletes the GPU |
| `forge/runpod-v2.mjs`, `forge/card-health.mjs` | The rental service's calls; which GPUs start reliably |
| `forge/pod/run.sh` | The whole session on the GPU, driven by in/plan.json: setup, the watchdog, downloads, teacher scores, then each rung (cut, fold, fewer, heal, blend, count, export) |
| `forge/pod/*.py` | The steps run.sh calls (prune, fold, heal, export, ...). The ways' contract: [forge/pod/WAYS.md](forge/pod/WAYS.md) |
| `forge/pod/ergo.py`, `forge/pod/selftest_ergo.py` | Amazon Ergo's layout for the pod steps (output similarity, router masking, 4-bit frozen experts for the heal: `load_4bit`, `save_healed`) and its dry run on a tiny stand-in. Handoff: [../docs/handoffs/lab-ergo.md](../docs/handoffs/lab-ergo.md) |
| `forge/plans/` | The Forge's own plans, the base for the Lab's form |
| `kit-common/` | The shared rental safety code: `safety.sh` (stall stop, download floor; `kc_watch_start` is the Forge's mode), its checks and `test-watchdog.sh` (no GPU needed) |
| `never-gate.mjs`, `lesson-ledger.mjs` | The never-taught gate forge.mjs runs before anything is rented |

Started from the Lab: `brain/src/forge_run.rs`. Read by the Lab: `brain/src/forge.rs`, `forge_ways.rs`.
