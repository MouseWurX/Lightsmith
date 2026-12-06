# Handoff: GUPPI speed dials and Gaming mode

Pull request: #31, branch `claude/project-thread-0udbej`. Plugins repo: the TACCO 0.3.1 mirror (merge after #31).
Code map: `brain/src/engine/MAP.md`. Spec and switches: `docs/guppi.md`.

## Code map locations

| Map | What this work touches there |
|---|---|
| `brain/src/engine/MAP.md` | `guppi.rs` (new), `args.rs`, `extras.rs`, `server.rs`, `mod.rs`; Gaming mode's `brain/src/gaming.rs` is listed there too |
| `brain/src/agent/MAP.md` | `live.rs`: the desk's hold for a game, the small-model override, engine notes into the chat |
| `core/MAP.md` | `src/plugins.rs`: the manifest's `games` key |
| `pages/plugins/MAP.md` | `src/lib.rs`: the keep-a-small-model switch; `catalog/star-citizen` 0.3.1 (TACCO) |

Also changed, no map of their own yet: `brain/src/settings.rs`, `settings_write.rs`, `config.rs`, `place.rs` (the new
settings and context sizes), `ui/settings-catalog.json` (two settings), `pages/settings/src/tests.rs` (setting count).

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
3. TACCO 0.3.0 (#34) is merged; this PR makes it 0.3.1 with `"games": ["StarCitizen.exe"]`. After #31 merges,
   mirror `pages/plugins/catalog/` to the plugins repository.

4. PRs #34 (TACCO) and #36 (Everyday) also add `pages/plugins/MAP.md`. Whichever merges later merges main in and
   keeps both sets of rows.

5. #51 removes Alt Codes. Once it merges, merge main into #31 and take the deletions; rerun
   `lightsmith-make-catalog` (TACCO 0.3.1 stays the only catalog change). Plugins PR #1 is already clean.

## What failed or was left

- Nothing failing. Settings write paths for the new keys are Lightsmith-only (ignored in `brain/tests/cases.json`).
- The Gaming role's model ignores Single model only during play, by design (the owner's spec).
