# Self-improvement: a model works on its own skills while the computer is free

Asked by the owner on Dec 26, 2026. Pull request 209, which also carries PR 143 (gaming pause) and PR 195 (stale lock).

## What it does

You schedule a run (Lab, Self-improvement: day and hours). Nothing runs unless you do. The run then works down a stack:

1. **Do skills help at all?** Every practice question with skills off, then on.
2. **Skills.** For each skill with questions: it reads what the model got wrong, rewrites the skill, tries the new version
   on the practice questions and, if it wins there, on the hidden test. A win on both waits as a finding. Up to 3 tries.
3. **Weight-space training**, then 4. **weak points and a queue of lessons**: listed, on hold until Models gives the methods.

Rules it keeps:

- **Nothing goes into use without your yes** in the app. Each installed version is kept, and any earlier one can be put back.
- **A skill gone through isn't gone through again.** The record is keyed by the model, the skill's text and its
  questions; it is eligible again only when one of those changes.
- **The run can't mark its own work.** The questions, hidden test and win rules (docs/improve-sets.md) and your choices
  are files the run only reads. It never shows the model a hidden question it got wrong, and the hidden test wears out after
  `hidden_uses` looks.
- **It can't act on the computer.** The model is offered only the sealed tools of docs/lookup-trial.md, with no internet.
- **It gives way.** It is an `away_only` job of the job queue (ops/job-queue/README.md, Windows only): 15 quiet minutes to
  start, stopped within about a second of use, every other job first. Each answer is written as it ends, so a stopped run
  carries on.
- **In parallel where it can be.** One loaded model answers 4 questions at once, across several skills. One skill's own
  steps (rewrite, practice, hidden test) can only follow each other.

## Code map

- `crates/brain/src/improve.rs`: the stack, rules, record, scheduling, routes. `improve_run.rs`: the run.
- `crates/brain/src/skill_versions.rs`: install and go back. `trial.rs`: one question and its marking.
- `crates/core/src/main.rs`: `bob-core --improve <home> <config.json>`, what the queue starts.
- `crates/pages/lab/src/tools/improve.rs`: the page.
- `ops/job-queue/runner.ps1`: `away_only`, `not_before`, `until`.
- Files, in `<home>/improve/`: `tests/` (given), `choices.json` (the app's), `record.json`, `run.json`, `work/` (the run's).

## Where the next stages go

`improve::stack` lists `weights` and `lessons` as held. A stage is built by giving it a state of `next` there and a step
in `improve_run::main` after the skills. Settled so far:

- Weights: a patch is a separate add-on with the same yes and undo, never a change to a model file. The model, the layers
  and the win rules come from Models. The test that picks a patch never judges it.
- Lessons: weak points come from practice answers and real failures, never the hidden test. A missing fact becomes a
  proposed Lightwell entry with its source; a weak ability becomes a lesson. A lesson is checked by something other than
  the model that wrote it, goes through the Lab's lesson filter and never-train guards, and is never repeated. You can see
  and remove what is queued. Training on it is a separate run you schedule.

## Checked, and not yet

- Checked: unit tests; a whole run against a stand-in model server (`crates/brain/tests/improve_run.rs`); the page against
  a stand-in brain; the queue on GitHub's Windows machine and on the desktop.
- Not yet checked in the app, or with a real model. Not measured: how fast the graphics card is freed, and whether 4 at
  once is faster than 1 on the desktop.
- Not built: collecting real failures from chats, which would make a skill eligible again.

## Next step

Questions and `rules.json` from Models go in `<home>/improve/tests/`. On the desktop: the new runner.ps1 (its restart needs
the owner's own go), this build, then one short scheduled run.
