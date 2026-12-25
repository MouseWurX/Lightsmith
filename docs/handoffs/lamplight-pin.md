# Handoff: Lightsmith's own Lamplight pin

Branch `claude/project-thread-yvgdpp-l48`, PR 77, from main.

## Where it stands

- Lightsmith's pinned engine moves from Bob's `brain-engine-46b12359` (can't load Qwen 4: "unknown pre-tokenizer
  type: 'qwen4'") to `lamplight-49b12359` in `MouseWurX/Lamplight` (pre-release). Per its PATCHES-Lamplight.md, 49 is
  48 (next56 plus 0284; loads Qwen 4) plus 0298 (no data out) and 0300 (draft-mtp no longer crashes on Qwen 4).
  Install as before: Lamplight's files over llama.cpp b12359 (CUDA or Vulkan); on CUDA `ggml-vulkan.dll` and
  `lamplight-vulkan.json` are left out (`drop_vulkan_over_cuda`, unchanged). Linux needs a CUDA 13 base, driver 580+
  (Lamplight's note; not checked here).
- Checksums in `brainEnginePin` match the release's `.sha256` files, and the downloaded files were hashed to check
  (win-x64 `c5d80089...`, linux-x64 `cae5f51f...`).
- The name style `lamplight-<n>b<base>` reads as Lamplight's release number wherever `brain-engine-<n>b<base>` was.
- Installed engines older than the pin are brought up to it by the engine keeper (`engine_keeper.rs`), as before.
- Qwen 4's MTP: `extras::QWEN4_MTP_FROM_BUILD = Some(49)`; `mtp_engine_ready` keeps it off on older Lamplight.
  On main the launcher still drops everyday MTP while the Conductor runs; PR 43 lifts that and adds the chat notes.

## Next

1. Done: speed A/B on the desktop with Lamplight 49 (docs/handoffs/mtp.md, PR 43).
2. The owner checks Qwen 4 in the real app on the desktop after the engine update (the Qwen 4 reasoning thread does this).
3. Merge PR 43 with this (both touch `mtp_engine_ready`; this one's release-number gate wins).

## Code map locations

- `crates/brain/src/MAP.md`, "Engine install and pin": `data/engine-releases.json`, `tools/engine-releases.mjs`,
  `releases.rs`, `engine_install.rs`, `engine_keeper.rs`, `engine/args.rs` `be_number`.
- `crates/brain/src/engine/extras.rs` `QWEN4_MTP_FROM_BUILD`, `mtp_engine_ready`.
- `crates/brain/tests/MAP.md`: `mtp_args.rs`, `engine_installs.rs`.
- `docs/decisions.md`: 2026-12-07 and 2026-12-08 entries.

## Lamplight 50 (Dec 8)

- Pin moved to `lamplight-50b12359`. Checksums: win-x64 `fd00a3d2...1ab0`, linux-x64 `2eb64128...faf6`; both
  match the release's `.sha256` files and the hashes of the downloaded files. Test: `releases.rs`
  `lamplight_50_is_the_pinned_engine`.
- 50 adds `/health` 204 while loading behind `LAMPLIGHT_HEALTH_LOADING=204`; not set by Lightsmith yet.
- Not changed: RunPod worker image (`crates/ui/src/panels.rs` WORKER_IMAGE, ops/runpod-worker) stays on 49.
- Needs a person: install on a real machine through Settings, Engines, and load a model.


## Lamplight 51 (Dec 17)

- Pin moved to `lamplight-51b12359` (pre-release). Checksums: win-x64 `9d23fe2f...c013`, linux-x64 `1c9276ce...4ac1`,
  from the release's asset digests. Test: `releases.rs` `lamplight_51_is_the_pinned_engine`.
- 51 is 50 plus patch 0328: GUPPI's fit counts the MTP draft context and the card's real free memory, then replans
  with the overage plus 512 MiB. This is the engine fix for the 628-712 MiB spill seen on npc with Qwen3.8 27B at 32K.
- On Vulkan builds the launcher sets `LLAMA_GUPPI_MARGIN_MIB=2048` (`engine/args.rs` `vulkan_build`,
  `VULKAN_MARGIN_*`), unless already set. Lamplight 52 (its PR 132) sets this itself; drop the key then.
  `LLAMA_GUPPI_KV_FLOOR=f16` is not the fix and is not set.
- Not changed: RunPod worker image stays on 50 until a 51 worker image is published.
- Needs a person: install on npc through Settings, Engines, load Qwen3.8 27B at 32K, and check the load log shows no
  "spilled ... into shared memory" line.

## After Lamplight 51

- The `LLAMA_GUPPI_MARGIN_MIB` key is set only for releases before 52, which set it themselves.
- From 51 the engine plans its own memory (docs/handoffs/model-memory.md, "Lamplight picks the context itself"), so a
  newer pin needs no new launcher settings.

## Lamplight 55 (Dec 24)

- Pin moved to `lamplight-55b12359` (pre-release), also in `data/rentjob/chat-pod.sh`. Checksums: win-x64
  `f117af05...c581`, linux-x64 `aac9391c...47b1`; the release's `.sha256` files and the hashes of the downloaded files
  agree. Test: `releases.rs` `lamplight_55_is_the_pinned_engine`.
- Why: it runs Mistral 5 Nano (NemoChonk) and reads long prompts with it faster on CUDA (Lamplight's 0422, by its notes;
  not measured here). It also fixes Gemma 4 stopping at warm-up with one chat (0469). `POST /context {"guppi": true}`
  still answers with the plan's `n_ctx`.
- Settings: experts, context and chat memory type are left to GUPPI; no `-ngl`, `--cpu-moe` or expert cache size is
  sent by default; NemoChonk's MTP stays off (Lamplight's advice, Dec 23).
- Not changed: the RunPod worker image stays on 50 until a newer worker image is published.
- Known fault in 55 (Lamplight's report, Dec 24): Gemma 4 can write broken text on CUDA while GUPPI is on. First-run
  setup's sets use Gemma 4 (E4B is the chat model on 8 GB cards, and the quick and picture model on larger ones; 26B
  is Office on 16 GB), so no release or installer goes out with 55
  without the workaround: `LLAMA_KQ_MASK_POS=0`, set only for Gemma 4 on a CUDA build of 55
  (`engine/args.rs` `gemma4_fault`; `data/rentjob/chat-pod.sh` for rented cards). Lamplight saw clean text on three
  prompts up to 6K tokens; tool jobs are untested. Release 56 has the fix, and both switch
  off there by themselves.
- Needs a person: update on the real PC, then load NemoChonk and Qwen3.6 35B and compare the size shown with the
  engine's.
