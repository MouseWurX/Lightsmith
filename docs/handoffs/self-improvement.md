# Self-improvement: a model works on its own skills while the computer is free

Asked by the owner on Dec 26, 2026. Pull request 209, which also carries PR 143 (gaming pause) and PR 195 (stale lock).

## What it does

You schedule a run (Lab, Self-improvement: day and hours). Nothing runs unless you do. The method is Models' (their
LOOP.md and RULES.md, version 4 of Dec 28; Bob commits 8f92d7d1 and bdc636d7):

1. **First checks**, once for each model and question set: the app against itself with other seeds, which must not come
   out clearly ahead or behind (twice means the test can't be trusted, and everything holds), then skills off against on.
2. **Weak points, the worst first.** A weak point is one kind of practice question. The model reads what it got wrong and
   changes at most 3 lines of the skill. An edit goes through a quick try (what it got wrong and as many it got right; at
   least 2 answers gained), the practice questions of its kind, then the hidden test, which goes step by step: the weak
   point's own questions first, stopping early either way, and the other kinds only after a win, to look for harm.
   Last, the very first version: a kind that slid 15 points or more below it holds the change back. No skill at all must not
   do better on practice, and a text that was never read is at most promising.
   After 3 failed edits a weak point needs lessons.
   - **Active**: kept. The next weak point builds on it, and all the finds go into use with the next new chat.
   - **Needs a fix**: it won, but hurt another kind. Held back, with the fix most likely to help as its label (`fixes.json`,
     worked out on practice questions). A skill edit the run makes itself, once: the model mends the text, and the mended one
     takes every test. If that fails the label moves on. Other fixes (weights, tool grammar, more bits, training) are only named.
   - **Promising**: tested again, first, when a hidden set arrives that it hasn't met, at most `more_tests` times, with
     its earlier answers counted. If the version in use has moved on, the same edit is made on the new one.
   - **Uncertain**: saved and left alone. **Clearly worse**: in the record, never tried again.
   - **Look back**: after every 3 kept changes the present version meets the last one proven good, once more with a new seed. When it is behind, all
     of them are taken back and their weak points open again.
3. **Queue of lessons**, for the weak points no edit fixed. Each lesson question is asked 4 times. Right 1 to 3 times: the
   shortest right reply becomes a lesson, tool calls included. Right 0 times: it goes on a list for a stronger teacher.
   Right 4 times: nothing to teach. No question is asked twice for the same model. You can see each lesson and remove it.
4. **Weight-space training**: listed; done outside the app (below).

Rules it keeps:

- **A clear win goes into use by itself** (owner, Dec 28, 2026: "start using it if its a clear win without asking"), with
  no question. The run still writes only to its own folder: the app installs what it found when a new chat starts
  (`improve::go_live`). A find kept by older rules never goes in: its weak point is open again. A skill edited by hand after the test keeps the person's text. Each installed version is kept, and any earlier one can be put
  back. Each win is a version of its own, so one can be undone and the later ones kept; that mix is untested, and says so.
  The finding shows each edit's fixed and broken answers and its 95% range.
- **You are told of each one** (owner, same day: "i should still be informed of the evolution"): `improve_history.rs` keeps
  one notice for each change that goes live and one for each taken back, oldest first, with what changed and why, what got
  better, what leaned the wrong way, what it replaced, and Undo. An open window shows one quiet line in the chat, nothing over
  your work. The run neither reads the list nor waits for it.
- **It never starts over.** A finished weak point is measured again only when the app, the model or the questions
  change, and opens again only if it then gets at least 3 of its 20 answers fewer right. No edit is tested twice.
- **The run can't mark its own work.** The questions, hidden test and win rules (docs/improve-sets.md) and your choices
  are files the run only reads. Of the hidden test the
  model that writes the edits gets only the tier and the kinds a change hurt; the numbers go in `hidden-results.json`, which the page shows you. The
  set wears out after `hidden_uses` changes. The app's own file tools can't open `<home>/improve/`.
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
  `improve_rules.rs`: the rules for a win, the step-by-step test and its numbers.
  `improve_history.rs`: the notices. `improve_lora.rs`: the trained add-on.
  `improve_needs.rs`: the fix a held change needs.
  `improve_lessons.rs`: the lessons, the rules a reply must keep, and the copy to the Lab.
- `crates/brain/src/skill_versions.rs`: install and go back. `trial.rs`: one question and its marking.
- `crates/core/src/main.rs`: `bob-core --improve <home> <config.json>`, what the queue starts.
- `crates/pages/lab/src/tools/improve.rs`: the page.
- `ops/job-queue/runner.ps1`: `away_only`, `not_before`, `until`.
- Files, in `<home>/improve/`: `tests/` and `checkpoints/` (given), `choices.json`, `lora.json` and `history.json` (the app's), and the run's:
  `record.json`, `run.json`, `work/`, `engine/` (the engine's own notes), `speed.json` (measured answers an hour),
  `hidden-results.json` (the hidden test in numbers, for you),
  `lessons.jsonl`, `needs-teacher.jsonl`. The app
  copies the lessons to the Lab's lesson set `self-improvement`, where Dataset filter and hand review read them.

## The trained add-on (one LoRA)

`improve_lora.rs`. Models' repair loop writes `<home>/improve/checkpoints/active.json` (`{ model, active: { n, lora, sha256 },
before }`; `lora` is a whole path, or one from that folder). When a new chat starts, the file it names is checked against its
sha256 and goes into use; missing or wrong, the last good one stays and the page says so. One file, never a stack, and never a
swap in the middle of a chat that is open. An older chat picked up later runs on the newer one too, read afresh, since the
engine starts again. "Go back one" on the page returns to the one before until a newer one is best. Undoing writes the add-on's sha256 in
`undone` of `<home>/improve/lora.json`; `repair.py` has to read that and go back too before its next round, or it builds on
what was undone (asked of Models on Dec 28, not there yet). A heal adapter picked by
hand in Fit a big model wins. The add-on's fingerprint is part of the model's id, so weak points are measured again with it and
the first version is kept with it. Nothing here makes an add-on: it needs Models' files on the computer. Checked with made-up files only;
with a real add-on on a real model it is unproven in our lab, as we have yet to test.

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
  cancel, undo one edit, leave out and remove a lesson all work.
- Not yet checked by a person in the app, or with a real model through a whole run.
- Measured on the desktop (Dec 26, a 26 GB model, 6 minutes each, with plain engine settings, not yet the chat's): 1, 2
  and 4 at once gave 6.8, 5.3 and 8.3 answers a minute. On the same 41 questions 1 at once got 37 right and 4 at once 32;
  too few to tell from luck. The graphics card was free 1.5 to 1.7 seconds after a stop.
- Not yet measured with the chat's settings: whether 4 at once is still faster, and as often right.
- `improve_rules.rs` gives the same numbers and verdicts, draw for draw, as Models' own program (answers.py) on 14 made-up
  tests (`crates/brain/tests/lab/improve-answers.json`), and `improve_needs.rs` the same labels as needs.py on 120. How often the method keeps a good or a bad change was only
  simulated, by Models: unproven in our lab, as we have yet to test.
- By count, first checks with 200 practice questions (20 of each of 10 kinds, all read) and 200 hidden ones are about 2,800 answers: near 6 hours at 8 a minute.
- Left out of Models' rules, agreed with them: the plain model's scores (the same file without a trained add-on: not
  built yet; once an add-on is in use they need an engine start of their own, never two models at once) and every trial but the skill
  edit, so the other labels rest on signs or a guess and say so. The first version is the first skill text, saved with the
  model that read it; another model starts the line of kept versions afresh.
- Not built: collecting real failures from chats; looking up a missing fact as a proposed Lightwell entry (every weak
  point gets skill edits first).
- Confirmed by Models: "got worse" means at least 3 of 20 answers.
- Confirmed by Models: the look back isn't counted as a use of the hidden set.

## Next step

On the desktop, this build first, then Models' version 4 `rules.json`, `fixes.json` and 200 hidden questions with groups in
`<home>/improve/tests/` (this build refuses older rules, the older build the new ones), then one short scheduled run.
