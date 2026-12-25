# model-lab: code map

The Forge, Lightsmith's runner for rented-GPU model making. Overview: [README.md](README.md). Handoff:
[docs/handoffs/forge-ways.md](../docs/handoffs/forge-ways.md).

| Path | What it holds |
|---|---|
| `forge/forge.mjs` | The PC side: rents one GPU (RunPod), uploads the plan, lessons and scripts, watches the run every minute, downloads the models and the watchdog's files (out/forge/safety/), deletes the GPU |
| `forge/runpod-v2.mjs`, `forge/card-health.mjs` | The rental service's calls; which GPUs start reliably |
| `forge/pod/run.sh` | The whole session on the GPU, driven by in/plan.json: setup, the watchdog, downloads, teacher scores, then each rung (cut, fold, fewer, heal, blend, count, export) |
| `forge/pod/*.py` | The steps run.sh calls (prune, fold, heal, export, ...). The ways' contract: [forge/pod/WAYS.md](forge/pod/WAYS.md) |
| `forge/pod/table_*.py`, `gguf_swap.py`, `table-tools.json`, `selftest_table.py` | Word-table training (Lab job Train word table and Forge plan `table_train`): trace import with the tool-name map (`table_lessons.py`), the training (`table_train.py`), one tensor into a GGUF (`gguf_swap.py`), CPU self-test. Model 1b on this machine (handoffs issue 65): `table_1b.py` (Latin mask, freed rows, ple2 slots, activation dumps, gate picked by dev-job passes or drift, state to go on across jobs), `ple2_fit.py` (layer-local ridge fit), `gguf_add.py` (new keys and tensors into a GGUF copy, in-place rewrites), `selftest_table_1b.py` (fake engine). Handoff: [docs/handoffs/word-table.md](../docs/handoffs/word-table.md) |
| `forge/plans/` | The Forge's own plans, the base for the Lab's form. Only the 10 that the code or the README names are kept; 29 one-off Bob-era run plans went in the 8 Dec 2026 cleanup (model recipes belong to the Models project) |
| `kit-common/` | The shared rental safety code: `safety.sh` (stall stop, download floor; `kc_watch_start` is the Forge's mode), its checks and `test-watchdog.sh` (no GPU needed); `hf_names.py` (every GGUF name on Hugging Face carries a standard quant type; `kc_hf_name_ok`, checked before every upload, also in `forge/pod/run.sh` publish_dir). Handoff: [docs/handoffs/hf-names.md](../docs/handoffs/hf-names.md) |
| `never-gate.mjs`, `lesson-ledger.mjs` | The never-taught gate forge.mjs runs before anything is rented |

Started from the Lab: `crates/brain/src/forge_run.rs`. Read by the Lab: `crates/brain/src/forge.rs`, `forge_ways.rs`.

No engine patches live here (Lamplight rule). The two lab-only llama.cpp patches (live control vector, act dump) were removed on
8 Dec 2026 and asked of Lamplight; until it offers them, `run.sh` skips any `pod:` patch name and the steering and act-dump steps skip themselves.
Cleanup handoff: [docs/handoffs/repo-cleanup.md](../docs/handoffs/repo-cleanup.md).
