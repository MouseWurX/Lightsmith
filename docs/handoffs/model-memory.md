# Handoff: how much memory the chat model takes, and for how long

From the first real use on a Windows PC with 32 GB of RAM and a 16 GB card (Dec 23): Qwen3.6 35B held 36 GB of
committed memory and left about 0.9 GB of RAM free.

## Places in the code map

- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): `idle_unload.rs`, `flow.rs` (`first_ctx`).
- `crates/brain/src/engine/mod.rs`: `Engines`; a clone is the same engines.
- [crates/pages/settings/MAP.md](../../crates/pages/settings/MAP.md): first-run setup's default model.

## Where it stands

- **Two loads for one answer.** A Medium or higher step asked for no size, so the model loaded at the engine's default
  (32K); the load after the job then asked for the long size (256K) and started it again. The first load now asks for
  the size the later one uses (`first_ctx`).
- **Shown as asleep while loaded.** The status pages looked at engines of their own, not the chat's. "Unload models"
  in Health stopped the wrong one too. There is one set of engines now.
- **Never unloaded.** Bob's idle unload had not been carried over. `idle_unload.rs` stops the engine once nothing used
  it for the time set (five minutes unless changed). "Always" mode keeps it, and so does an engine that says it is
  answering (`GET /slots`).
- **Setup's default model.** A newer generation of the recommended model's family that is already here, complete, and
  fits is picked over it (Qwen 4 35B over Qwen3.6 35B). Setups already finished keep their model.

## Next step

Not yet checked in the app.
