# Handoff: PR #30, brain port slice 6 (the Lab's job runner)

**Status (8 Dec 2026): merged in #30.** The review and merge steps below are done; only the check in the app is left. The staged
branch `claude/port-slice6` is retired in the repo cleanup (a git bundle copy is kept in the project's shared files).

Branch `claude/project-thread-fmdjci`. Updated with each push.

## What it is

The staged branch `claude/port-slice6` landed on main: the 10 commits after slice 5 (#16), cherry-picked with `-x`.
The Lab's job runner in the Rust brain (POST /api/lab/start, /api/lab/stop, the queue and its timer), Lab jobs for
Challenges, the ladder, lesson set export, Peek inside, the expert switch, the usage map, free steps, the training
protocol and pipelines, mixing and stacking, taking out the refusal habit, and the lesson builder's survey. All off by
default (group `lab-jobs`). Code: `crates/brain/src/lab_run.rs`, `lab_jobs.rs`, `lab_queue.rs`, `lab_peek.rs`,
`lab_steps.rs`, `lab_merge.rs`, `lab_survey.rs`; tests `crates/brain/tests/lab_run.rs`. Status per route: `crates/brain/PORT.md`.

## Code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), section "The Lab": every file this slice adds or changes.
- [crates/brain/PORT.md](../../crates/brain/PORT.md): the Lab jobs row (what is left).
- `crates/brain/src/lib.rs` `ROUTES`, group `lab-jobs`.
- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): `Link::unload_all` (a Lab job frees the card).

## State

- Linux: `TZ=America/Edmonton cargo test --locked -p lightsmith-brain -p bob-core` passes.
- Windows failed 9 tests in `lab_run.rs` on the first CI run (the slice had never been built on Windows). Fixed in
  "Lab jobs: pass on Windows": test paths built with join, the "stopped" message names programs without .exe, and
  Peek inside stops its engine before it reports none held (a real race, seen on Windows). Waiting for CI on all three.
- Needs the owner's review before merge (AGENTS.md: Lab changes).

## Next

1. All three builds green, owner's review, merge.
2. Then lab-run5 (`claude/port-brain-lab-run5`, 5 more Lab job commits: library/add, guard/chat, learn, senses,
   turbo, context, diffusion, full). Cherry-picked locally on top of this; one lib.rs conflict and a duplicate
   `lab_library` module fixed; Linux tests pass.

## Not yet checked in the app
