# Handoff: the last Lab routes, ported to the Rust brain (slice 13)

Branch `claude/project-thread-qt8xl5`. Updated with each push.

## What it is

Slice 13 of the Rust-brain-only plan: the `/api/lab/*` routes Node still answered on main 18efa84. Diffing Bob 4ac3ae6's
Lab routes against `brain/src/lib.rs` `ROUTES` left 67 routes, about 4,800 lines of Node, so the slice is split three
ways by what each part's code needs:

| Part | Routes | Node source | State |
|---|---|---|---|
| A (this branch) | `/api/lab/lessons/{try,done,reset}`, `/plus/*` | lab-lessons.js, lab-plus.js | ported, tested |
| A, next | `/api/lab/watch/*` (fNRI recordings), then `/best/*` | lab-watch.js, public/lab-watch-math.js, lab-weights.js; lab-best.js | not started; Best answers needs part B's Teach it |
| B | `/api/lab/write`, `/build`, `/build/sample`, `/mistakes`, `/forge/hf`, `/teach/*` | lab-write.js, lab-build*.js, lab-mistakes.js, lab-hf.js, lab-teach*.js | another thread |
| C | `/api/lab/console/*` (19 routes) | lab-console.js | another thread; drives rented machines, never contacted in tests |

## Code map

- [brain/src/MAP.md](../../brain/src/MAP.md), section "The Lab": `lab_learn.rs` (Lessons added), `lab_plus.rs` (new),
  `lab_play.rs` (`pages_post` now routes `plus`), `lab_jobs.rs` (`save_recipe` shared by POST /api/lab/recipe and
  loading a shared recipe).
- `brain/src/lib.rs` `ROUTES`, group `lab-jobs`: `POST /api/lab/lessons/*`, `POST /api/lab/plus/*`.
- Status per route: [brain/PORT.md](../../brain/PORT.md), rows "Learn > Lessons" and "My Lab's extras".
- Tests: `brain/tests/lab_learn.rs` `lessons_try_it_and_progress`, `brain/tests/lab_run.rs` `my_lab_extras`, unit tests
  in `lab_plus.rs`.

## State

- Lessons and My Lab's extras: ported and tested with fake engines (no real model). Not yet checked in the app.
- Divergences written in PORT.md: a Try it doesn't count as use of the brain (the Rust engine has no such count yet);
  a taste-test side is picked by a RandomState hash, not crypto.randomInt.

## Next step

Part A: port `/api/lab/watch/*` (needs `cleanRecording`, `specialise`, `inWords`, `skillMap`, `cleanDials`, `targetsOf`
from public/lab-watch-math.js and `weightMap`, `changeMap`, `shade` from lab-weights.js; `lab_peek.rs ask_traced`
already exists), then `/api/lab/best/*` once part B's Teach it (`planTeach`, `trainerState`, `foldAdapter`) is in.

## What failed

Nothing yet.
