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

    {"practice":{"min_net":4,"max_p":0.2},"hidden":{"min_net":5,"max_p":0.05},"max_slower":1.25,"hidden_uses":5,"rounds":{"practice":2,"hidden":4}}

Models sets the numbers.

- `rounds` (optional, 1 each): how often each question is asked. Each round has its own sampling seed, the same for both
  versions; the app's own temperature stays.
- `min_net`: answers it newly gets right minus those it newly gets wrong, at least this many for one round over the set
  (all rounds added up, divided by the number of rounds).
- `max_p`: exact one-sided sign-flip test over each question's net difference, its rounds added up. With one round it is
  the sign test (15 better, 5 worse is 0.021).
- `max_slower`: the new version may take at most this many times the old one's tokens.
- `hidden_uses`: after this many looks the hidden set counts as worn out and the loop stops using it.

Without rules.json a run does nothing.

## Weak points

The middle of a practice id, `p-<kind>-01`, is the weak point it belongs to. The worst is worked on first. All its
questions name the same `skill`, the one its edits change.

## Lesson questions

`l-<kind>-01`, with the same kinds as the practice questions; only those of weak points that no edit fixed are used. Each
is asked 4 times with the skill's present text, every time with another seed. A question that is also a practice, hidden
or held-out question (Lab, `guards/held-out.jsonl`) is skipped. Every question needs a check that a wrong reply fails,
because a reply that passes can become a lesson.

## The hidden test

`hidden.jsonl` goes in the same folder. The model in a run can't read it: it has no file tool, and what it is shown is
built from practice questions only. In the app, the assistant's own file tools refuse everything under `improve/`. The
rows of a hidden test hold a fingerprint and right or wrong, and are deleted when it ends. The record, the log and the
page say win or no win. Anyone or anything else with access to the computer's files can still open the file.
