# Handoff: brain port lab-run5 (more Lab jobs)

**Status (8 Dec 2026): merged in #50.** The review and merge steps below are done; only the check in the app is left. The staged
branch `claude/port-brain-lab-run5` is retired in the repo cleanup (a git bundle copy is kept in the project's shared files).

Branch `claude/project-thread-fmdjci`. Updated with each push. Follows slice 6 (#30, merged).

## What it is

The staged branch `claude/port-brain-lab-run5`: its 5 commits past slice 6, cherry-picked onto main. Lab jobs in the
Rust brain for the lesson library's Add a set, Guard rails practice's sandbox turn, the Learn tab's experiments, Give it
eyes and ears, the MTP (Turbo) page, the long-context page, diffusion brains, and bringing in a full-size brain. All off
by default (group `lab-jobs`).

## Code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), section "The Lab": `lab_play.rs`, `lab_learn.rs`, `lab_library_add.rs`,
  `lab_hf.rs`, `lab_senses.rs`, `lab_turbo.rs`, `lab_context.rs`, `lab_diffusion.rs`, `lab_full.rs` (new).
- `crates/brain/src/lib.rs` `ROUTES`, group `lab-jobs`. Status per route: [crates/brain/PORT.md](../../crates/brain/PORT.md).
- Tests: `crates/brain/tests/lab_run.rs`, `lab_learn.rs`, `lab_library_hf.rs`; parity homes `brain/tests/homes/lab-*`.

## State

- Cherry-pick: one `lib.rs` conflict (routes from both sides kept) and a duplicate `lab_library` module removed.
- Tests build paths with join (the Windows fix from #30), applied to the new tests too.
- A Lab test ("a step ends with the brain") failed once in a full local run and passed on reruns. Likely cause: the
  fake programs wrote each log line in two writes, so two running at once could merge lines. Now one write per line.
- Windows CI: parity differed on Give it eyes' reader ids (`here-...`, the end of the reader's full path in base64,
  so each machine's temp folder and slashes). Ignored in `crates/brain/tests/cases.json` like the Forge's keep file ids.
- Linux: `TZ=America/Edmonton cargo test --locked -p lightsmith-brain -p bob-core` passes. Windows and Mac: CI.
- Needs the owner's OK to merge (Lab change; he said "merge on green" for slice 6).

## Next

Green on all three, merge. Then the mkdir fix on top of the tools chain (the web search thread lands it up to tools2).

## Not yet checked in the app
