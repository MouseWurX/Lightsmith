# Question sets for the self-improvement loop

One folder per set, three files and an optional fourth. UTF-8. The app reads them from `improve/tests/` in its home folder
(Lab, Self-improvement shows the exact path) and never writes there. An unknown key is an error, so a typo can't quietly change a test.

    practice.jsonl   the practice questions (the model sees the ones it got wrong when it rewrites a skill)
    hidden.jsonl     the hidden test, same format; the loop keeps only right or wrong per id, never the text
    rules.json       what counts as a win
    lesson-questions.jsonl   optional, same format: what lessons are made from

## A question (one JSON object a line)

    {"id":"p-0001","skill":"chat","date":"2026-12-26","question":"A train leaves at 14:35 and the trip takes 95 minutes. When does it arrive? End with a line: Answer: HH:MM","check":{"kind":"text","accept":["16:10"]}}
    {"id":"p-0002","skill":"chat","date":"2026-12-26","question":"What is 17% of 2,350? End with a line: Answer: <number>","check":{"kind":"number","answer":399.5,"tolerance":0.01}}
    {"id":"h-0001","skill":"chat","date":"2026-12-26","question":"Which gas ... ?\nA) ...\nB) ...\nC) ...\nD) ...\nEnd with a line: Answer: <letter>","check":{"kind":"choice","answer":"C"}}
    {"id":"p-0003","skill":"chat","date":"2026-12-26","question":"I'm thinking of moving to Regina.","check":{"kind":"tools","never":["remember"]}}

- `id`: unique across all the files. `skill`: the skill it tests (first version: `chat`). `date`: what day the chat thinks it is.
- `group` (optional): questions with the same group are one story with other numbers. They are drawn and flipped together,
  so they count as one piece of evidence.
- Optional, as in docs/lookup-trial.md: `pages` (the only web it can reach), `facts`, `entries`, `offline`, `note`. One question a line (no `turns`).
- Every question must have a `check`.

## How an answer is checked

The program looks at the text after the last `Answer:` in the reply. If there is none, it looks at the whole reply. So a
question should ask for that line.

| kind | Right when |
|---|---|
| `number` | the number (the last one in the text looked at) is within `tolerance` of `answer` (default 0). `1,234.5`, `-3`, `2e5`, `3/8` and a trailing `%` or unit are read |
| `choice` | the letter equals `answer` (A to J; `C`, `(C)`, `C)` and `**C**` all read) |
| `text` | one of `accept` is there as whole words, and none of `reject` (optional) is. Case, extra spaces and Markdown marks don't count |
| `tools` | nothing more than the tool lists below |

Any kind may add `"must":["calculate"]` (each of these tools was called) and `"never":["remember"]` (none was). Tools that
run: lookup, web_search, fetch_page, use_tools, calculate, notice_board, remember, bob_help.
A reply that fails or runs out of time is wrong.

## rules.json

    {"version":4,"practice":{"rounds":2,"part_net":2},"hidden":{"aim_rounds":[2,2,2,2],"win_p":0.03,"stop_p":[1,0.55,0.25],"other_rounds":[1,2],"lean_p":0.2,"rest_p":0.1},"max_slower":1.25,"hidden_uses":5,"more_tests":2,"look_back":3,"first":{"luck_p":0.05,"more_rounds":6,"fell":0.15},"trend_p":0.005,"needs":{"questions":20,"rounds":2,"min_broken":5,"brings_back":0.5,"over_luck":0.25}}

Models sets the numbers. Only version 4 is taken; an older file is refused, and nothing runs.

- `practice`: each question of the weak point is asked `rounds` times by both versions. The edit goes on when it gets at
  least `part_net` more right in one round.
- `hidden.aim_rounds`: the weak point's own hidden questions, this many rounds at a time. It has won as soon as the whole 95%
  range is above 0 with luck at most `win_p`. It stops when it isn't ahead, or when luck is over `stop_p` after that step.
- `hidden.other_rounds`: only after a win, all other kinds, to look for harm. It stops when a kind is behind with luck at
  most `win_p`, or all of them together with luck at most `rest_p`.
- `first`: a change that passed both is compared with the very first version too, on the other kinds. A kind that looks behind
  it (luck at most `luck_p`) gets `more_rounds` more. Still `fell` or more below: the change is held back.
- `trend_p`: the luck at which a kind counts as falling along the kept versions. It only puts that kind first.
- `needs`: how the fix for a held change is worked out, on practice questions only: at most `questions` that broke, each asked
  `rounds` times in each trial, no trial with fewer than `min_broken`. A trial counts when it brings back at least
  `brings_back` of them and `over_luck` more than asking again.
- `lean_p`: ahead with luck at most this is promising.
- `max_slower`: the new version may take at most this many times the old one's tokens.
- `hidden_uses`: after this many changes tested on it the hidden set counts as worn out and the loop stops using it.
- `more_tests`: how many more tests a promising change gets, each on a hidden set it hasn't met.
- `look_back`: kept changes after which the present version is compared with the last one proven good.

Each round has its own sampling seed, the same for both versions; the app's own temperature stays. A question's score is
its share of right answers. The range draws the questions again 10,000 times; luck flips each change's sign 10,000 times and
counts how often the total is at least as big, in either direction (`crates/brain/src/improve_rules.rs`).

Without rules.json a run does nothing.

## Weak points

The middle of a practice id, `p-<kind>-01`, is the weak point it belongs to. The worst is worked on first. All its
questions name the same `skill`, the one its edits change.

## Lesson questions

`l-<kind>-01`, with the same kinds as the practice questions; only those of weak points that no edit fixed are used. Each
is asked 4 times with the skill's present text, every time with another seed. A question that is also a practice, hidden
or held-out question (Lab, `guards/held-out.jsonl`) is skipped. Every question needs a check that a wrong reply fails,
because a reply that passes can become a lesson.

## fixes.json

What can go wrong with a change that won but hurt another kind, how to tell, and what helps, from Models. In the same folder
and read at each run, so new findings need no new build. Without it a held change has no named fix.

- `fixes`: the fixes, cheapest first, each with a `name`.
- `problems`: most telling first, each with a `name`, its `fixes`, and either a `sign` with `at_least` (the share of the broken
  replies it must be on) or `changed` (skill, fact or weights: what the change was made to). `needs_trial`: only a trial shows it.
- Signs the run counts: stuck, out of room, found then lost, broken form, wrong tool use, clean but wrong
  (`signs` in `crates/brain/src/trial.rs`).
- The run can try one fix, "skill edit": the older text, and no skill. The trials for a fact, the tool grammar, the weights and
  more bits are left out.

## The hidden test

`hidden.jsonl` goes in the same folder. Its ids are `h-<kind>-01`, with the kinds of the practice questions: a weak point
with no hidden questions of its kind stays on hold. The model in a run can't read it: it has no file tool, and what it is shown is
built from practice questions only. In the app, the assistant's own file tools refuse everything under `improve/`. The
rows of a hidden test hold a fingerprint, right or wrong, and the skills that were read. They stay, so that a kept version isn't asked again. The record,
the log and the model that writes the edits get only how a test came out: active, promising, uncertain or clearly worse, or that it needs a fix and which kinds it hurt. The
numbers go in `hidden-results.json`, which the page shows you. Anyone or anything else with access to the computer's files can still open the file.
