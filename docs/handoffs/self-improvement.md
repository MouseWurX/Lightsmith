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
3. **Queue of lessons**, for the weak points no edit fixed. Each lesson question is asked 4 times. Right 1 to 3 times: the
   shortest right reply becomes a lesson, tool calls included. Right 0 times: it goes on a list for a stronger teacher.
   Right 4 times: nothing to teach. No question is asked twice for the same model. You can see each lesson and remove it.
4. **Weight-space training**: listed; done outside the app (below).

Rules it keeps:

- **Nothing goes into use without your yes** in the app. Each installed version is kept, and any earlier one can be put
  back. Each win is a version of its own, so one can be undone and the later ones kept; that mix is untested, and says so.
  The finding also shows the final version against the one in use, on the practice questions.
- **It never starts over.** A finished weak point is measured again only when the app, the model or the questions
  change, and opens again only if it then gets at least 3 of its 20 answers fewer right. No edit is tested twice.
- **The run can't mark its own work.** The questions, hidden test and win rules (docs/improve-sets.md) and your choices
  are files the run only reads. Of the hidden test only win or
  no win is kept or shown; it wears out after `hidden_uses` looks. The app's own file tools can't open `<home>/improve/`.
- **It can't act on the computer.** The model is offered only the sealed tools of docs/lookup-trial.md, with no internet.
- **It gives way.** It is an `away_only` job of the job queue (ops/job-queue/README.md, Windows only): 15 quiet minutes to
  start, stopped within about a second of use, every other job first. Each answer is written as it ends, so a stopped run
  carries on.
- **In parallel where it can be.** One loaded model answers 4 questions at once, which keeps it busy the whole time.
  Weak points come one after another, since each edit builds on the last win.
  It is started with the chat's own engine settings (`Engine::trial`: memory types, guesses, placement), so what is
  measured is what you chat with. When 4 don't fit, it takes as many as do.

## Code map

- `crates/brain/src/improve.rs`: the stack, rules, record, scheduling, routes. `improve_run.rs`: the run.
  `improve_lessons.rs`: the lessons, the rules a reply must keep, and the copy to the Lab.
- `crates/brain/src/skill_versions.rs`: install and go back. `trial.rs`: one question and its marking.
- `crates/core/src/main.rs`: `bob-core --improve <home> <config.json>`, what the queue starts.
- `crates/pages/lab/src/tools/improve.rs`: the page.
- `ops/job-queue/runner.ps1`: `away_only`, `not_before`, `until`.
- Files, in `<home>/improve/`: `tests/` (given), `choices.json` (the app's), and the run's:
  `record.json`, `run.json`, `work/`, `engine/` (the engine's own notes),
  `lessons.jsonl`, `needs-teacher.jsonl`. The app
  copies the lessons to the Lab's lesson set `self-improvement`, where Dataset filter and hand review read them.

## Where the next stages go

A stage is built by giving it a state of `next` in `improve::stack` and a step in `improve_run::Run::all`. Settled so far:

- Weights: nothing to build. Models makes a repaired model file of the same size outside the app and keeps the original.
  To the loop it is a changed model file, so the finished weak points are measured again. `weights` stays listed as held.
- Lessons: built. The question's own check marks a reply, and `improve_lessons::fault` checks the rules of Models' lesson
  scorer that can fail here (C1 to C4, C6, D1, D4, D5). Practice, hidden and held-out questions never become lessons.
  Whether a job was done well (R4) still needs Models' scorer or a hand review before training, so lessons say they are
  unread. Training on them is a separate run you schedule. A missing fact should become a proposed Lightwell entry.

## Checked, and not yet

- Checked: unit tests; a whole run against a stand-in model server (`crates/brain/tests/improve_run.rs`); the page against
  a stand-in brain; the queue on GitHub's Windows machine and on the desktop.
- An agent opened the page in the real app on Linux (Dec 26), with made-up findings, lessons and queue folder: schedule,
  cancel, use a new version, undo one edit, leave out and remove a lesson all work.
- Not yet checked by a person in the app, or with a real model through a whole run.
- Measured on the desktop (Dec 26, a 26 GB model, 6 minutes each, with plain engine settings, not yet the chat's): 1, 2
  and 4 at once gave 6.8, 5.3 and 8.3 answers a minute. On the same 41 questions 1 at once got 37 right and 4 at once 32;
  too few to tell from luck. The graphics card was free 1.5 to 1.7 seconds after a stop.
- Not yet measured with the chat's settings: whether 4 at once is still faster, and as often right.
- Not built: collecting real failures from chats; looking up a missing fact as a proposed Lightwell entry (every weak
  point gets skill edits first).
- Confirmed by Models: `min_net` counts for one round, and "got worse" means at least 3 of 20 answers.

## Next step

Models' `practice.jsonl`, `rules.json`, hidden questions and lesson questions go in `<home>/improve/tests/`. On the desktop: the new runner.ps1 (its restart needs
the owner's own go), this build, then one short scheduled run.
