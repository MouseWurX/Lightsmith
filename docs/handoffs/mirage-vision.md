# Handoff: Mirage vision (lightsmith-vision)

Branch `claude/project-thread-rzj8vd`. Updated 6 December 2026.

## What this is

The owner asked for lightweight, realtime computer vision: for the assistant in general (reading the screen) and for
TACCO (the Star Citizen plugin) in game. Mirage by Cactus Compute does scene description, object detection, text
reading (OCR), segmentation, spatial relations and small decisions in one pass, from a 21.6 MB file (51.3M
parameters, mostly 2-bit). Cactus reports 74 ms on a Galaxy S26 NPU and 107 ms on its CPU.

- Licence: Apache-2.0 for the weights (huggingface.co/Cactus-Compute/mirage) and the engine releases
  (huggingface.co/Cactus-Compute/cactus). Lightsmith downloads pinned, checksummed copies and does not ship them.
- Runtime: Cactus's own engine (`libcactus`), published for Windows x64 and arm64, Mac, Linux and more. CPU only on
  a PC: it never touches the graphics card. Lamplight (llama.cpp) can't run Mirage's architecture.
- Cactus's Python package sends anonymous usage counts by default. Lightsmith calls the engine's C functions
  directly, so that code never runs.
- Known limits (Cactus and early testers): Latin script only for text, accents often wrong, the record is not a
  substitute for a chat model's judgement (31.3 on VQAv2 when a small text model reads it).

## Where it stands

- `vision/` crate: pinned download of engine and weights, the helper program (`lightsmith-vision serve`), the
  brain-side client that starts, restarts once and stops it, a record reader, a thread policy, and a `look` command
  that times the model on a PNG.
- Off by default. Nothing in the app calls it yet.
- Verify command passes on Linux (cloud). The helper's pipe, restart and stop are tested end to end with a stand-in
  engine. The real engine has not been loaded by this code yet: Hugging Face is blocked from the cloud sandbox.
- **Not yet checked in the app.**

## Decision waiting on the owner

How Mirage runs: a small helper program (recommended: an engine crash can't take chat down), inside the brain, or
asking Lamplight to port it. This branch builds the helper. When decided, add the entry to docs/decisions.md.

## Speed on npc

Measured with Cactus's Python package on npc's CPU (9800X3D), synthetic pictures only. Results: pending (the run is
in progress; this section gets the numbers).

## Code map locations

- [vision/MAP.md](../../vision/MAP.md): every part of the crate.
- `Cargo.toml` (workspace members): `vision`.
- To come: `brain/src/` route and chat tool for vision, `docs/guppi.md` and `brain/src/engine/guppi.rs` (thread count
  in Gaming mode, PR 31), `pages/plugins/src/views/copilot.rs` (TACCO, PR 34).

## Next steps

1. `lightsmith-vision look PICTURE.png --dir DIR` on npc with the real engine: confirm it loads, compare speed with
   the Python numbers, and save one full record here so `look.rs` reads the real field names.
2. Screen capture (Windows Graphics Capture for a game window, then Mac and Linux), behind the vision setting.
3. Brain: a setting "Vision" (off), a route that looks at a picture or the screen, and a chat tool that uses it.
4. TACCO: read HUD text on a timer while the game runs (text-only pass, shrunk frame), when the owner turns it on.
5. GUPPI: the helper's thread count in Gaming mode (CPU only, so no card placement), once PR 31 is merged.

## What failed or was left out

- Hugging Face is unreachable from the cloud sandbox, so the real engine was only run on npc.
- No GPU path: Cactus publishes CPU builds for PCs. That suits gaming (the card stays with the game).
