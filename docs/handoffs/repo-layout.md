# Handoff: repository layout (22 Dec 2026)

The owner asked for few top-level folders on GitHub and a structure as clean as the code maps. This follows Bob's
ICM Architect skill (Bob `app/src/skill-refs/icm-architect`, MIT, after Van Clief and McDermott's Interpretable
Context Methodology): one folder, one job; a small entry file; every folder states its job in a `MAP.md`; inventory and
every reference found before anything moves.

## What moved

| Before | After |
|---|---|
| `app/ brain/ core/ quick/ shell/ talk/ term/ ui/ pages/` | `crates/<same>` (same places relative to each other, so `../` paths between crates hold) |
| `model-lab/` | `forge/` (the kit and the installer still put it beside the program as `model-lab`, the name the app looks for) |
| `tools/job-queue/`, `cloud/runpod-worker/` | `ops/job-queue/`, `ops/runpod-worker/` (beside `ops/installer/`) |
| `ARCHITECTURE.md`, `CONTRIBUTING.md`, `RELEASES.md` | `docs/` |

Done by one script, kept outside the repository: git mv for every move, then root-relative paths and relative Markdown
links rewritten (code: comment lines, `include_str!` and `#[path]` only; test fixtures never), then every relative
Markdown link checked. New: `crates/MAP.md`, `ops/MAP.md`, `docs/MAP.md`, and the "Where things go" section in
AGENTS.md.

## Code map

- [CODEMAP.md](../../CODEMAP.md), [crates/MAP.md](../../crates/MAP.md), [ops/MAP.md](../../ops/MAP.md),
  [docs/MAP.md](../MAP.md).

## State

- Full verify on Linux on the moved tree (main 4ae8c32 plus the move): build passes, 2,030 tests pass. The first run
  caught one rewrite inside the plugin catalog (two Star Citizen knowledge files are pinned by hash); the catalog
  and `.jsonl` files are now never rewritten.
- One relative link was already broken before the move and is unchanged: `forge/forge/README.md` points at Bob's
  `docs/BOBS-OWN-MODELS.md`.

## Next

- Open branches: merge main; git's rename detection carries most edits. New crates go under `crates/`, programs
  that run outside the app under `ops/`, nothing new at the root.
- Once the installer pull request and this one are both on main, the `model-lab/` fallback in `kit.yml` can go.
