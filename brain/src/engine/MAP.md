# The engine launcher: code map

Starts, stops and restarts Lamplight (llama-server). The only place in the repo that does (AGENTS.md). Everything
except `server.rs` is pure: the computer comes in as arguments (`Facts`, `Memory`), so tests pass fakes.

| File | What it holds |
|---|---|
| `mod.rs` | The module list. |
| `args.rs` | Which program to run (`exe_path`, `pick_exe`) and `build_args`: the whole command line and environment for one load, in Bob's order. Sections: hand args, KV cache, placement (`--fit`, `--n-cpu-moe`), the Conductor (`Cond`: reading step, expert cache, fill), templates, then speculative decoding (the Lab's Turbo pick, the one draft model, then everyday MTP). `Built.notes` carries the one-line notes for the chat. |
| `extras.rs` | One small function per switch. Speculative decoding: `mtp_args` (the model's own head, or an `mtp-*.gguf` beside it), `mtp_sidecar`, `everyday_turbo_args` ("MTP for everyday models"), `table_guesses` (Qwen 4: 1 guess when part sits in RAM, 2 when all on the card), `mtp_note` (why MTP is off, as a note), `draft_num_args`, `spec_types`, `copy_guess_args`, `keep_guesses_args`, `spec_gate_env`, `mtp_spare_env`, `guess_dial_env`. Conductor: `conductor_on`, `read_step_for`, `fill_env`, `load_step_by_speed`. |
| `gguf.rs` | Reads a GGUF header only. `Info.mtp` counts MTP layers only when `.nextn.eh_proj` tensors are really there; `mtp_in_header` keeps the header's count for a file whose layers were cut. |
| `guppi.rs` | GUPPI's speed dials (`guppiDials`, off by default): context size pick, hand-set values pin one dial, notes. See `docs/guppi.md`. |
| `memory_ladder.rs` | Gives memory back live through `POST /context` instead of stopping the engine. |
| `server.rs` | `Engine::start` / `stop`, `/health` wait (connect time limit only), crash restart, `take_notes`. |
| `js.rs` | Readers that answer settings questions the way Bob's JavaScript did. |

Tests: `brain/tests/engine_args.rs` (parity with Bob; cases in `brain/tests/engine/cases.json`, where `unlikeBob`
marks a case Lightsmith changes on purpose), `brain/tests/mtp_args.rs` (MTP never off without a note),
`brain/tests/guppi_args.rs`, `brain/tests/engine_life.rs`, `brain/tests/memory_ladder_live.rs`.
