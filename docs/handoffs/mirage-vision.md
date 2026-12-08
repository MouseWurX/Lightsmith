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

## Owner's decision (8 December 2026)

After the screenshot results the owner chose to keep PR 48 as a draft: nothing merges until a better Mirage release
or another vision model is worth trying. Resume from "Next steps" below.

## Earlier question (withdrawn)

How Mirage runs: a small helper program (recommended: an engine crash can't take chat down), inside the brain, or
asking Lamplight to port it. This branch builds the helper. When decided, add the entry to docs/decisions.md.

## Speed on the desktop (6 December 2026)

Measured with Cactus's own Python package (cactus-compute 4.3.1, engine 4.2.2, its usage counts off) on the desktop's CPU
(9800X3D), on made-up test pictures only, no game running. 3 warm-up and 20 timed passes each.

| Picture | Median | p95 |
|---|---|---|
| 1920x1080 desktop-style, 6 lines of text | 401 ms | 404 ms |
| 512x512, small text | 452 ms | 457 ms |
| 2560x1440 game HUD, 4 lines | 391 ms | 396 ms |

- About 2.5 passes a second at any size: the engine shrinks every picture to the same input first. Far from Cactus's
  107 ms phone CPU figure. Text-only or objects-only passes save only 5 to 10 percent (about 377 and 368 ms).
- Loads in 0.8 s, about 220 MB of RAM at peak, graphics card unused. `libcactus.dll` 1.97 MB, sha256
  b0e7cdb1258a7463c450376f642ca235fc630e2472ba1b6bf5585a31f86c5841; `mirage.cact` 20.6 MB, matches the pin.
- **The engine's thread setting does nothing on Windows**: same speed at 1 to 16 threads, about ten cores busy at
  every setting. So the helper now limits itself (`vision/src/cpu.rs`): core affinity to the last N cores and
  below-normal priority. Whether that holds the speed at 2 cores beside a game is unproven in our lab, as we have yet
  to test.
- Text: all lines found. HUD lines came back exact apart from "TARGET: CUTLASs BLACK4.2 km" (true: "TARGET: CUTLASS
  BLACK 4.2 km"). Desktop text: 3 of 6 lines exact, the rest with letter swaps ("Flle Edit Vew", "successtully",
  "Waming"). Good for HUD numbers a couple of times a second; screen reading needs a check pass (for example the chat
  model reading the text with the picture's context).
- Objects: rough labels (a crosshair called "arrow icon", a fuel bar "button") and a wrong place for one label. Don't
  build decisions on object names yet.
- Record keys from engine 4.2.2: scene, objects, regions, text, relations, events, reasoning. Boxes on a 0 to 1000
  grid per axis. The full record for the HUD picture is in the benchmark notes on the desktop;
  copy it here once readable from the cloud.

## Star Citizen screenshots (7 December 2026)

Mirage on real public game screenshots, on the desktop's CPU (about 0.4 s a picture), each compared with what is
really there. Pictures, marked-up copies and scoring stay on the desktop (not in the repo: other people's images).

| Test | What it did | What it missed |
|---|---|---|
| Cockpit HUD, 12 shots (current HUD, Squadron 42, older) | Big clean text: captions, mission lines | Small HUD text: of 259 lines, 5 exact, 26 near, 228 missed. Never read speed, shields, ammo, missiles, target name or distance. 1 of 5 ships ahead boxed; no crosshair or target markers. Some cockpits called "street with cars" |
| People, 16 shots (three armour sets seen 3 to 4 times, NPC groups, a crowd) | Standing people: 15 of 16, tight boxes | Groups and far people: 3 of 19, crowd 0. Can't tell armour sets apart (different sets get the same words); labels drift (cyclist, action figure) |
| Ships in flight, 14 shots (7 types) | Near ships boxed 13 of 16 | Never named a type (car, insect, model train); tiny far ships 0 of 6 |

Forms (yes/no, counts, short text) gave the same answer on every picture: don't use them.

Verdict: not usable for the HUD, ship spotting or gang recognition on its own. Its one reliable game use is a person
box for a standing person, which a separate picture-matching model could compare against reference pictures.
Outside games it reads large clean screen text. Cactus's Python package also asks Hugging Face on every model load;
Lightsmith's helper does not (it checks its own files and downloads only what is missing).

## Code map locations

- [vision/MAP.md](../../vision/MAP.md): every part of the crate.
- `Cargo.toml` (workspace members): `vision`.
- To come: `brain/src/` route and chat tool for vision, `docs/guppi.md` and `brain/src/engine/guppi.rs` (thread count
  in Gaming mode, PR 31), `pages/plugins/src/views/copilot.rs` (TACCO, PR 34).

## Next steps

1. `lightsmith-vision look PICTURE.png --dir DIR --threads 2` on the desktop with the real engine: confirm it loads, that the
   CPU limit holds (two busy cores) and the speed it gives, and save one full record here so `look.rs` reads the
   real field names (today it reads them tolerantly).
2. Screen capture (Windows Graphics Capture for a game window, then Mac and Linux), behind the vision setting.
3. Brain: a setting "Vision" (off), a route that looks at a picture or the screen, and a chat tool that uses it.
4. TACCO: read HUD text on a timer while the game runs (text-only pass, shrunk frame), when the owner turns it on.
5. GUPPI: the helper's thread count in Gaming mode (CPU only, so no card placement), once PR 31 is merged.

## What failed or was left out

- Hugging Face is unreachable from the cloud sandbox, so the real engine was only run on the desktop.
- No GPU path: Cactus publishes CPU builds for PCs. That suits gaming (the card stays with the game), but caps speed at
  about 2.5 passes a second on the desktop.
- The engine ignores its thread setting on Windows; worked around in the helper process (cpu.rs), not in the engine.
