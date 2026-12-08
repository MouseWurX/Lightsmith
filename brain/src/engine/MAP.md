# Code map: the engine (`brain/src/engine/`) and Gaming mode

Only this folder starts, stops or restarts Lamplight (AGENTS.md). Review-required area (ARCHITECTURE.md).

| File | What it holds |
|---|---|
| `mod.rs` | `Engines`: the main engine, the computer's facts read at each load, and Gaming mode's small-model override (`play`, `set_play`). |
| `args.rs` | `build_args`: the llama-server command line and environment, equal to Bob's (`tests/engine_args.rs`). `Built` carries the args, the context size used and GUPPI's notes and the MTP note. Its last section is speculative decoding: the Lab's pick, the one draft model, then everyday MTP, which runs while the Conductor drives too. |
| `extras.rs` | One small pure function per switch or lever: KV cache types (`mem_type_of`), YaRN (`stretch_plan`, `yarn_args`), the Conductor's steps and expert cache, lock in RAM, model families. Speculative decoding: `mtp_args` (the model's own MTP head, or an `mtp-*.gguf` beside it), `everyday_turbo_args` ("MTP for everyday models"), `qwen4_guesses` / `qwen4_head_note` (Qwen 4: 3 guesses with Qwen's new MTP head, 1 and a note with the old or an unknown one, GUPPI on or off; head told by `gguf::Info.mtp_head`), `mtp_note` (why MTP is off, as a note), `mtp_engine_ready` / `QWEN4_MTP_FROM_BUILD` (Qwen 4's head waits for a Lamplight fix), `draft_num_args`, `spec_types`, `mtp_spare_env`, `spec_gate_env`. |
| `guppi.rs` | GUPPI's speed dials (`guppiDials`, off by default): context-size pick, hand-set values pinned with a note, Fast mode keeping a picked KV cache type. |
| `memory_ladder.rs` | Frees memory one rung at a time through `POST /context` instead of stopping the engine (`engineTuning.memoryLadder`). |
| `server.rs` | `Engine`: start, wait for `/health`, stop, restart after a crash; the notes list (`take_notes`); `Opts` (context, CPU, Gaming card plan, lock). |
| `gguf.rs` | Reads a model file's header (architecture, context length, KV shape per token, experts). `Info.mtp` counts MTP layers only when the `.nextn.eh_proj` tensors are really there; `mtp_in_header` keeps the header's count for a file whose layers were cut. |
| `js.rs` | Readers that answer as JavaScript does, so ported checks keep the same edges. |

Next to it:

| File | What it holds |
|---|---|
| `brain/src/gaming.rs` | Gaming mode (`gamingAuto`, off by default): game detection (plugin `games`, store folders), the 10 s close, placing the small model (`place_small`), the real process list per system, the watch thread. |
| `brain/src/agent/live.rs` | The desk's hold for a game (`park_for_game`, `release_game_hold`, `game_over`), `EngineLink`'s play override and its notes into the chat. |
| `core/src/plugins.rs` | The plugin manifest, including `games`. |
| `pages/plugins/src/lib.rs` | The Plugins page, including "Keep a small model running while you play". |

Tests: `brain/tests/engine_args.rs` (parity with Bob; in `brain/tests/engine/cases.json`, `unlikeBob` marks a case
Lightsmith changes on purpose), `brain/tests/mtp_args.rs` (MTP never off without a note), `brain/tests/guppi_args.rs`.

Spec, switches and status: `docs/guppi.md`. Handoffs: `docs/handoffs/guppi-gaming.md`, `docs/handoffs/mtp.md`.
