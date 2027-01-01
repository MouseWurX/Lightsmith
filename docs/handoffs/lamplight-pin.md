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

## Lamplight 56 (Dec 25)

- Pin moved to `lamplight-56b12359` (pre-release), also in `data/rentjob/chat-pod.sh`. Checksums: win-x64
  `82c30a4e...2a03`, linux-x64 `04437ddc...bcc5`; the release's `.sha256` files and the hashes of the downloaded files
  agree. Test: `releases.rs` `lamplight_56_is_the_pinned_engine`.
- Why: GUPPI no longer sets the position mask for models with a sliding window (Lamplight's 0506), so Gemma 4 writes
  clean text on CUDA. This is a stopgap by Lamplight's own notes: the cause is still open, and the true fix comes in a
  later release. Tool jobs on 56 with a graphics card are untested. `gemma4_fault` stays for a computer still on 55.
- The log should say at load: "the position mask (0026) stays off: this brain has a sliding window".
- Also on by default in 56, by Lamplight's notes and not measured here: Mistral 5 Nano's reading memory holds experts
  while it writes (0513, writing went from about 59 to 63 tokens a second on the desktop), and crash fixes for several chats (0477).
- **Linux with an NVIDIA card:** the Linux files of 55 and 56 load only with CUDA 12 libraries. llama.cpp b12359 has a
  CUDA 12.8 and a CUDA 13.5 Ubuntu build, and the installer took the newest, so Lamplight's CUDA file could not load
  there. It now takes the CUDA 12 build (`engine-releases.json` `baseNvidia`, `engine_install.rs` `base_of`). Rented
  cards fetched CUDA 13 libraries too and fell back to building Lamplight on the rental; `chat-pod.sh` now fetches
  what the file names. Windows files are built with CUDA 13 and were right. Neither was run on a card.
- `parity.rs`: a weekday check-in's next time may be three days off (same change as in PR 191).
- Needs a person: update on the real PC, load Gemma 4 and read a long answer, then a tool job.

## Lamplight 57 (Dec 26)

- Pin moved to `lamplight-57b12359` (commit a912d7de), also in `data/rentjob/chat-pod.sh`. Checksums from Lamplight:
  win-x64 `889e6f0e...2707`, linux-x64 `4019f198...19cc`. The files were not downloaded here to compare; the installer
  checks them. Test: `releases.rs` `lamplight_57_is_the_pinned_engine`.
- Why: its memory plan (GUPPI) reads every part of a split model, so DeepSeek V4.1 Flash is planned by the engine and
  the launcher's own placement (up to 56) no longer applies. See [split-models.md](split-models.md).
- From 57 the launcher leaves the expert cache to the engine too: the "MoE expert cache" switch adds nothing there
  (`engine/args.rs`, `plans`). Lamplight asked for this: `--moe-cache-cpu-share 1` sends missed experts past its drive
  cache and fills the RAM.
- It keeps 56's Gemma 4 fix. Linux still needs CUDA 12, Windows CUDA 13.
- Needs a person: update on the real PC, then load the usual model and DeepSeek V4.1 Flash.

## Lamplight 58 (Dec 26)

- Pin moved to `lamplight-58b12359` (commit 25e50b7f), also in `data/rentjob/chat-pod.sh`. Checksums: win-x64
  `4049f172...2b7e`, linux-x64 `3efdcd34...ea2e`; the release's `.sha256` files and GitHub's own file hashes agree. The
  files were not downloaded here. Test: `releases.rs` `lamplight_58_is_the_pinned_engine`.
- Why: by its notes, dense models such as Phi-4 14B crashed at load with flash attention and an 8-bit chat memory,
  which is how Lightsmith starts every model (`-fa on -ctk q8_0 -ctv q8_0`). 58 fixes that.
- 58 also turns off a hand-set `--moe-cache-cpu-share` when experts come from the drive. Lightsmith sends none from 57
  on, so this changes nothing here. Its other new engine features are off unless asked for.
- CUDA needs are those of 57: 12 on Linux, 13 on Windows.
- Open: Qwen 4 always gets `--spec-draft-n-max 1`, because `extras.rs` `table_guesses` takes `--fit` as "partly in RAM"
  and `--fit on` is always sent. Lamplight's notes use 3. Not changed until 1, 2, 3 and off are timed on a real card.
- Needs a person: update on the real PC, then load the usual model.

## Lamplight 59 (Dec 27), never merged: 60 took its place

- Pin moved to `lamplight-59b12359`, also in `data/rentjob/chat-pod.sh`. Checksums: win-x64 `01cedd9d...829c`, linux-x64
  `0eee181d...5e5c`; the release's `.sha256` files agree. The files were not downloaded here. Test: `releases.rs`
  `lamplight_59_is_the_pinned_engine`.
- Why: its memory plan (GUPPI) adds a repeat guesser beside Qwen 4's MTP head. Lamplight measured coding jobs 14 to 31%
  faster; not measured here yet.
- The launcher no longer sets `LLAMA_SPEC_GATE=0.3` for Qwen 4 with MTP from 59 on (`engine/extras.rs` `repeat_guesser`),
  because the gate pauses that guesser. Other models keep it, and a gate set by hand in Engine tuning stays.
- 59 drops the oldest saved chats from RAM to keep about 3 GB free. The launcher's `--cache-ram` is still an upper limit.
- Not in 59, by Lamplight's notes: its newest DeepSeek fixes (283, 287) and the LoRA fixes (289). Lightsmith's chat
  doesn't switch LoRAs per request.
- CUDA needs are those of 58: 12 on Linux, 13 on Windows.
- Before merging: time Qwen 4 on 58 and 59, and check that DeepSeek V4.1 Flash still loads, answers and keeps its
  prompt on 59 as it does on 58.

## Lamplight 60 (Dec 29)

- Pin moved to `lamplight-60b12359` (commit fdf0d9f7, a pre-release), also in `data/rentjob/chat-pod.sh`. Checksums: win-x64
  `3ff77645...886c`, linux-x64 `5988ca33...571f`; GitHub's own file hashes agree, and the Linux file was downloaded and
  matches. Test: `releases.rs` `lamplight_60_is_the_pinned_engine`.
- Why: it picks every setting nobody chose. What Lightsmith passes to it: [engine-plans-all.md](engine-plans-all.md).
- CUDA needs are those of 59: 12 on Linux, 13 on Windows.
- Measured on a 16 GB card with 32 GB of RAM (Dec 31), 58 with the old command against 60 with the new one, two counted starts
  each, words written a second in tokens. Qwen 4 35B WICK-3-R IQ3_XXS: prose 151 to 146, new code 186 to 215, a small edit to a
  given file 183 to 293. 60 chose 65,536 tokens of chat (58 was told 32,768), q8_0 and MTP with up to 3 guesses.
- DeepSeek V4.1 Flash IQ1_M on 60: ready in 102 s (149 s on 58), a second question read 120 tokens and reused 4,187, both
  answers right, 1.9 to 2.9 tokens a second. Lowest free RAM 2.7 GB.
- Not checked: whether the edited file came back complete (the replies of those starts weren't saved). Not yet checked in the
  app by a person.
