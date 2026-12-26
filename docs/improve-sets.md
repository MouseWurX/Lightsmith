# Question sets for the self-improvement loop

One folder per set, three files. UTF-8. The app reads them from `improve/tests/` in its home folder
(Lab, Self-improvement shows the exact path) and never writes there. An unknown key is an error, so a typo can't quietly change a test.

    practice.jsonl   the practice questions (the model sees the ones it got wrong when it rewrites a skill)
    hidden.jsonl     the hidden test, same format; the loop keeps only right or wrong per id, never the text
    rules.json       what counts as a win

## A question (one JSON object a line)

    {"id":"p-0001","skill":"chat","date":"2026-12-26","question":"A train leaves at 14:35 and the trip takes 95 minutes. When does it arrive? End with a line: Answer: HH:MM","check":{"kind":"text","accept":["16:10"]}}
    {"id":"p-0002","skill":"chat","date":"2026-12-26","question":"What is 17% of 2,350? End with a line: Answer: <number>","check":{"kind":"number","answer":399.5,"tolerance":0.01}}
    {"id":"h-0001","skill":"chat","date":"2026-12-26","question":"Which gas ... ?\nA) ...\nB) ...\nC) ...\nD) ...\nEnd with a line: Answer: <letter>","check":{"kind":"choice","answer":"C"}}
    {"id":"p-0003","skill":"chat","date":"2026-12-26","question":"I'm thinking of moving to Regina.","check":{"kind":"tools","never":["remember"]}}

- `id`: unique across practice and hidden. `skill`: the skill it tests (first version: `chat`). `date`: what day the chat thinks it is.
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

    {"practice":{"min_net":10,"max_p":0.05},"hidden":{"min_net":5,"max_p":0.05},"max_slower":1.25,"hidden_uses":5}

The numbers above only show the shape; Models sets them.

- `min_net`: questions it newly gets right minus those it newly gets wrong, at least this many.
- `max_p`: exact one-sided sign test over the questions that changed (15 better, 5 worse is 0.021).
- `max_slower`: the new version may take at most this many times the old one's tokens.
- `hidden_uses`: after this many looks the hidden set counts as worn out and the loop stops using it.

Both versions answer with the same sampling seed. Without rules.json the loop reports the counts and proposes nothing.
