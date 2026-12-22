# Handoff: the last Lab routes, ported to the Rust brain (slice 13)

Branch `claude/project-thread-qt8xl5`. Updated with each push.

## What it is

Slice 13 of the Rust-brain-only plan: the `/api/lab/*` routes Node still answered on main 18efa84. Diffing Bob 4ac3ae6's
Lab routes against `crates/brain/src/lib.rs` `ROUTES` left 67 routes, about 4,800 lines of Node, so the slice is split three
ways by what each part's code needs:

| Part | Routes | Node source | State |
|---|---|---|---|
| A (this branch) | `/api/lab/lessons/{try,done,reset}`, `/plus/*`, `/watch/*` (fNRI) | lab-lessons.js, lab-plus.js, lab-watch.js, public/lab-watch-math.js, lab-weights.js | ported, tested |
| A, next | `/api/lab/best/*` | lab-best.js | ported and tested on a branch built on part B's Teach it (PR 157); its own PR opens when 154 and 157 are on main |
| B | `/api/lab/write`, `/build`, `/build/sample`, `/mistakes`, `/forge/hf`, `/teach/*` | lab-write.js, lab-build*.js, lab-mistakes.js, lab-hf.js, lab-teach*.js | another thread |
| C | `/api/lab/console/*` (19 routes) | lab-console.js | another thread; drives rented machines, never contacted in tests |

## Code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), section "The Lab": `lab_learn.rs` (Lessons added), `lab_plus.rs` (new), `lab_watch.rs` (new), `lab_best.rs` (new), `lab_queue.rs` (the queue's watch starter),
  `lab_play.rs` (`pages_post` now routes `plus`), `lab_jobs.rs` (`save_recipe` shared by POST /api/lab/recipe and
  loading a shared recipe).
- `crates/brain/src/lib.rs` `ROUTES`, group `lab-jobs`: `POST /api/lab/lessons/*`, `POST /api/lab/plus/*`, `POST /api/lab/watch/*`, `POST /api/lab/best/{plan,start,use,parts}`.
- Status per route: [crates/brain/PORT.md](../../crates/brain/PORT.md), rows "Learn > Lessons", "My Lab's extras", "fNRI" and "Best answers".
- Tests: `crates/brain/tests/lab_learn.rs` `lessons_try_it_and_progress`, `crates/brain/tests/lab_run.rs` `my_lab_extras`, `fnri_scans` and `best_answers`,
  unit tests in `lab_plus.rs`, `lab_watch.rs` and `lab_best.rs`.

## State

- Lessons, My Lab's extras, fNRI and Best answers: ported and tested with fake engines (no real model). Not yet checked in the app.
- Divergences written in PORT.md: a Try it doesn't count as use of the brain (the Rust engine has no such count yet);
  a taste-test side is picked by a RandomState hash, not crypto.randomInt.

## Next step

Open the Best answers PR once PR 154 and part B's PR 157 are on main. Then a person runs each page once in the app
with a real brain: a Lessons Try it, a taste test, an fNRI scan on Brain Engine, and Best answers with the Trainer pack.

## What failed

Nothing yet.
