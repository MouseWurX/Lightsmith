# Self-improvement: a model works on its own skills while the computer is free

Asked by the owner on Dec 26, 2026. Pull request 209, which also carries PR 143 (gaming pause) and PR 195 (stale lock).

## What it does

You schedule a run (Lab, Self-improvement: day and hours). Nothing runs unless you do. The method is Models' (their
LOOP.md and RULES.md):

1. **First checks**, once for each model and question set: the app against itself with other seeds, which must not win
   (twice means the test can't be trusted, and everything holds), then skills off against on.
2. **Weak points, the worst first.** A weak point is one kind of practice question. The model reads what it got wrong and
   changes at most 3 lines of the skill. An edit goes through a quick try (what it got wrong and as many it got right; at
   least 2 answers gained), the whole practice set, then the hidden test. A win waits for your yes, and the next weak
   point builds on it, so you get one version with all the finds. After 3 failed edits a weak point needs lessons.
3. **Queue of lessons** and **weight-space training**: listed, on hold (below).

Rules it keeps:

- **Nothing goes into use without your yes** in the app. Each installed version is kept, and any earlier one can be put back.
- **It never starts over.** A finished weak point is measured again only when the app, the model or the questions
  change, and opens again only if it then gets at least 2 answers fewer right. No edit is tested twice.
- **The run can't mark its own work.** The questions, hidden test and win rules (docs/improve-sets.md) and your choices
  are files the run only reads. Of the hidden test only win or
  no win is kept or shown; it wears out after `hidden_uses` looks. The app's own file tools can't open `<home>/improve/`.
- **It can't act on the computer.** The model is offered only the sealed tools of docs/lookup-trial.md, with no internet.
- **It gives way.** It is an `away_only` job of the job queue (ops/job-queue/README.md, Windows only): 15 quiet minutes to
  start, stopped within about a second of use, every other job first. Each answer is written as it ends, so a stopped run
  carries on.
- **In parallel where it can be.** One loaded model answers 4 questions at once, which keeps it busy the whole time.
  Weak points come one after another, since each edit builds on the last win.

## Code map

- `crates/brain/src/improve.rs`: the stack, rules, record, scheduling, routes. `improve_run.rs`: the run.
- `crates/brain/src/skill_versions.rs`: install and go back. `trial.rs`: one question and its marking.
- `crates/core/src/main.rs`: `bob-core --improve <home> <config.json>`, what the queue starts.
- `crates/pages/lab/src/tools/improve.rs`: the page.
- `ops/job-queue/runner.ps1`: `away_only`, `not_before`, `until`.
- Files, in `<home>/improve/`: `tests/` (given), `choices.json` (the app's), `record.json`, `run.json`, `work/` (the run's).

## Where the next stages go

`improve::stack` lists `lessons` and `weights` as held. A stage is built by giving it a state of `next` there and a step
in `improve_run::Run::all`. Settled so far:

- Weights: a side test at Models for now, not a stage. A patch would be a GGUF LoRA beside the model with the same yes
  and undo, never a change to a model file.
- Lessons: weak points come from practice answers and real failures, never the hidden test. A missing fact becomes a
  proposed Lightwell entry with its source; a weak ability becomes a lesson. A lesson is checked by something other than
  the model that wrote it, goes through the Lab's lesson filter and never-train guards, and is never repeated. You can see
  and remove what is queued. Training on it is a separate run you schedule.

## Checked, and not yet

- Checked: unit tests; a whole run against a stand-in model server (`crates/brain/tests/improve_run.rs`); the page against
  a stand-in brain; the queue on GitHub's Windows machine and on the desktop.
- Not yet checked in the app, or with a real model. Not measured: how fast the graphics card is freed, and whether 4 at
  once is faster than 1 on the desktop.
- Not built: collecting real failures from chats; looking up a missing fact as a proposed Lightwell entry (every weak
  point gets skill edits first); making the lessons, which needs questions whose answers a program can check.
- Our own reading of Models' rules: `min_net` counts for one round, and "got worse" means at least 2 answers.

## Next step

Models' `practice.jsonl`, `rules.json` and hidden questions go in `<home>/improve/tests/`. On the desktop: the new runner.ps1 (its restart needs
the owner's own go), this build, then one short scheduled run.
