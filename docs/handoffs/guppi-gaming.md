# Handoff: GUPPI speed dials and Gaming mode

Pull request: #31, branch `claude/project-thread-0udbej`. Plugins repo: Lightsmith-plugins #1 (merge after #31).
Code map: `brain/src/engine/MAP.md`. Spec and switches: `docs/guppi.md`.

## Where it stands (6 Dec 2026)

- Built, all off by default: Automatic speed settings (`guppiDials`), Gaming mode when a game starts (`gamingAuto`),
  a small model during play for game plugins (`keepModelWhilePlaying`, plugin.json `games`).
- Tested: `cargo build --release --locked --workspace && cargo test --release --locked --workspace` pass on Linux
  (709 tests); the Windows process list compiles (`cargo check --target x86_64-pc-windows-gnu`). Engine parity with
  Bob holds with the switches off.
- Waiting on the owner's review (engine launcher). Not yet checked in the app.

## Next steps

1. A person tries it on npc (lock-file rule first): the context sizes GUPPI picks on the 16 GB card, Star Citizen and
   a Steam game starting and closing mid-task, the small model's placement and speed beside the game.
2. Lamplight: a `POST /context` key to unlock and relock locked RAM live (request in `docs/guppi.md`); then an
   "unlock" rung on the memory ladder and GUPPI may lock on his own.
3. TACCO (the Star Citizen plugin thread) replaces the plugin as 0.3.0; whichever Lightsmith PR merges second keeps
   `"games": ["StarCitizen.exe"]` in its plugin.json and catalog.json.

## What failed or was left

- Nothing failing. Settings write paths for the new keys are Lightsmith-only (ignored in `brain/tests/cases.json`).
- The Gaming role's model ignores Single model only during play, by design (the owner's spec).
