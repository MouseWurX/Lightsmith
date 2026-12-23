# ops/security-jobs: map

Unattended runs in which a local model repairs old public Python packages with known CVEs. Repairs that pass the
project's own security tests become lessons in the Lab's lesson-set format. Not part of the app build.

| File | What it holds |
|---|---|
| run.py | The runner: the model's tools (`Desk`), clean-copy grading (`grade`), the engine (`Server`), one job (`attempt`), the lesson set (`write_up`), job check (`check`). Finished runs are kept, so a re-queued job carries on. |
| sandbox.py, box/ | `Box`: Python in WebAssembly (wasmtime). No network, no other files, limits on time and memory. `box/start.py` fills in what that Python lacks; `box/shims/` are stand-ins for `ssl` and `PIL`. |
| plan.example.json | Models, their share of the night, thinking and sampling settings. |
| build/ | Makes the job set, in order: `sel.py` (advisories), `fetch.py` (hand-picked list), `shape.py`, `prep.py` (which tests fail before and pass after), `build.py` (writes and proves each job). `fake_model.py` replays the real fix to test the runner. |

The kit folder also needs `wasi/python.wasm`, `site/` (pytest and the packages' dependencies, pure Python), `lib/`
(wasmtime for the computer's system) and `jobs/`. They are third-party files, so they are not in the repository.

Handoff: docs/handoffs/security-jobs.md.
