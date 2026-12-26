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

- **Starting context.** The automatic size (256K for Qwen3.6 35B, 64K in the Office session, for any model) is the
  largest that fits this computer, never under 32K (`place.rs` `settle_auto`, `auto_ctx`). It is worked out from the
  model's file, its chat memory per token, the card and the RAM free before the load, less a margin of 9% of the RAM
  (1.5 to 4 GB). A size picked by hand is not touched. Settings shows the fitted size as Automatic.
- The rule counts a mixture of experts larger than the card whole in RAM. That is from one measurement: a 20.8 GB
  model held 20.6 GB of RAM with 14.8 GB of the card in use as well. There the model itself, not the context, takes
  most of the RAM, so a smaller context alone frees little.

- **Lamplight picks the context itself.** From 51 on, GUPPI in the engine is on by default. It plans the context, the
  chat memory type, the experts and the reading steps, and overrides `-c`, `-ctk`, `-ub`, `--fit-target` and
  `--moe-cache-mib`. So on Lamplight 51 and newer the fitted size above is only a request, the 32K and 256K loads
  seen on Dec 23 differed only in what Lightsmith believed, and a size picked by hand in Settings changes nothing in
  the engine. The fitted size counts on older Lamplight, on plain llama.cpp, and with `LLAMA_GUPPI=0`.
- After a load the launcher asks the engine what it planned (`POST /context {"guppi": true}`) and uses that size
  everywhere (`Engine::sizes_itself`). Asking for another size no longer loads the model again.
- The launcher's own Conductor is the default only for Lamplight 43 to 50. NemoChonk's MTP head is not used by
  itself (slower with experts in RAM, by Lamplight's tests).

- Measured on the real PC (Dec 23, build 5b8bdbe7, Lamplight 51): the engine held 65,536 while Settings showed 32K;
  free RAM fell to 180 MB while Qwen3.6 loaded; it left memory after about five minutes. The first answer was still
  followed by one more load with the same settings: the first named no size and the second named the default (32K).
  `is_loaded` now sees those as one load. NemoChonk 2-bit, planned by GUPPI, wrote 59 to 60 tokens a second at 32K, 64K
  and 128K.
- NemoChonk 2-bit's free RAM in the same runs (a download was running): about 21.7 GB before, 1.2 to 1.4 GB at the
  lowest, whether at 32K, 64K or 128K, with the card full (15.2 GB). So the context hardly moves the RAM; the experts
  kept in RAM do. This fits `ram_need` counting a mixture of experts larger than the card whole in RAM.

## Next step

Open: a way to have the engine honour a context size picked by hand (needs a key from Lamplight), and Settings showing
the engine's own size as Automatic.

Not yet checked in the app. Check the rule against measured memory at 32K, 64K and 128K (queued on the real PC, with
another model) and correct `ram_need` if it is off. Sizes on computers other than that one are unproven in our lab, as
we have yet to test.
