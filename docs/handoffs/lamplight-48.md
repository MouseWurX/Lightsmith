# Handoff: Lightsmith installs Lamplight 48

Branch `claude/project-thread-yvgdpp-l48` (pull request below in the PR list), from main.

## Where it stands

- Lightsmith's pinned engine moves from `brain-engine-46b12359` (Bob's release, can't load Qwen 4: "unknown
  pre-tokenizer type: 'qwen4'") to `lamplight-48b12359` in `MouseWurX/Lamplight` (pre-release; next56 plus patch
  0284; loads Qwen 4). Install as before: Lamplight's files over llama.cpp b12359 (CUDA or Vulkan); on CUDA
  `ggml-vulkan.dll` and `lamplight-vulkan.json` are left out (`drop_vulkan_over_cuda`, unchanged).
- Checksums in `brainEnginePin` match the release's `.sha256` files, and the downloaded files were hashed to check
  (win-x64 `66953f3f...`, linux-x64 `0e3d595d...`).
- The new name style `lamplight-<n>b<base>` reads as release 48 everywhere the old `brain-engine-` name was read.
- Installed engines older than the pin are brought up to it by the engine keeper (`engine_keeper.rs`), as before.
- Qwen 4's MTP stays off: Lamplight 48 still crashes on `--spec-type draft-mtp` for Qwen 4 (fix is patch 0300, a
  later release). `extras::mtp_engine_ready` keeps it off whether the Conductor runs or not; PR 43 adds the chat note.

## Next

1. The owner checks Qwen 4 in the real app on npc after the engine update (the Qwen 4 reasoning thread does this).
2. When Lamplight ships patch 0300, pin that release and set `QWEN4_MTP_FROM_BUILD` to its number.

## Code map locations

- `brain/src/MAP.md`, "Engine install and pin": `data/engine-releases.json`, `tools/engine-releases.mjs`,
  `releases.rs`, `engine_install.rs`, `engine_keeper.rs`, `engine/args.rs` `be_number`.
- `brain/tests/MAP.md`: `mtp_args.rs`, `engine_installs.rs`.
- `docs/decisions.md`: 2026-12-07 entry.
