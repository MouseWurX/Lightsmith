# Handoff: Lightwell used without being told

The owner asked on 27 Dec 2026 how to get models to use Lightwell more often without training them. Before this, the app looked
every message up itself ([lightwell-lookup.md](lightwell-lookup.md)), but only by the message's own words, once. Models called
`lookup` in 7 of 150 runs of the Models project's last test, and 11 of its 17 wrong answers had no note and no tool call.

## Code map locations

- `crates/brain/src/lightwell_again.rs`: the three new looks and their words.
- `crates/brain/src/library.rs` `search_near`; `library_pack -- again` shows what a web search would bring, with no model.
- `crates/brain/src/agent/live.rs`: `look_up` (web searches), `look_again`, `shelf_given` (what the turn was given already).
- `crates/brain/src/agent/flow.rs` `check_reply`, `crates/brain/src/agent/guards.rs` `says_unknown`, `names_from_nowhere`.

## How it works

The rule behind all three: don't ask the model to remember the library, look for it.

1. **A web search is a lookup too** (`beside_search`). Models go to the web unasked far more often than to `lookup`, and their
   search has other words than the question. The packs are searched with those words, by the same fit check as for a message,
   and up to 3 entries go under the results. When the web had nothing, the nearest fill up the 3, and are called only near.
2. **"I don't know" is checked before it is given** (`after_unknown`). When an answer to a question says it doesn't know, the
   app sends it back once with the 3 nearest entries, and says to call `lookup` or `web_search`, whichever wasn't used
   this turn. The next answer takes the first one's place. Nothing is sent back when both were used, or when the message asks
   nothing. A question with "my", "I" or "our" in it is not sent to the web. One
   about the user's own day ("What did I have for breakfast?", "am I", "have I") is not sent back at all: only they know.
   It comes before "You now have every tool ...", which loaded every tool and read the whole prompt again.

3. **A made-up answer is caught by its names** (`after_made_up`). With the library's note beside the question and no tool
   called, an answer that names things found in neither the note nor the chat goes back once and is pointed to `lookup`. In
   the browsing test on Qwen 4 (27 Dec 2026), 13 of the 19 wrong answers were like that: the note had the first step, and
   the model made up the rest. Only with a note: without one, a right answer from general knowledge names new things too.
   Names, not numbers, and only for questions in English.

An answer goes back once a turn, for 2 or 3, never both.

Each entry is given once a turn. No new setting: all follow Look up knowledge, and the second still points to the web when
that is off. Not for another device's jobs. A cloud chat head isn't sent back, since each ask costs money.

The tool's description, its replies and the note beside a message are word for word as before.

To compare with and without: `"lookAgain": false` in settings.json turns off all three looks and nothing else. It is for tests, so it
is on no page. `lookup_trial` takes it through `--settings` and writes down each answer that was sent back
([lookup-trial.md](../lookup-trial.md)).

## New words the model sees

Under web results:

    The user's knowledge library was searched for this too. Use what answers the question, and name the source:

Under a web search that found nothing:

    The web search found nothing. These entries in the user's knowledge library come nearest to the search. They may be about something else, so use one only if it answers the question:

After "I don't know", with entries:

    You said you don't know, but not every place was looked in. These entries in the user's knowledge library come nearest to the question. They may be about something else:
    (entries)
    If one of them answers it, answer from it and name the source. If not, call lookup with other words for it, or web_search. Then write your whole answer again: it replaces your last one. If nothing has it, say so in a line.

With none: `... looked in. Before you say so, call lookup with other words for it, or web_search. Then write ...`. Only the
tools not used yet are named.

When an answer names things from nowhere (new on 28 Dec 2026):

    Your answer names Pevrel Lunt and Harrowm, but nothing you were given says so, and you looked nothing up. The note beside the question may be only the first step to the answer: call lookup for the next one, and go on until you have it. Then write your whole answer again: it replaces your last one. If the library doesn't have it, say which part is from your own knowledge.

## Measured

**The check for made-up names, on saved answers** (no model run): of Qwen 4's answers on npc that had a note and no tool
call, it flags 12 of 13 wrong ones, and none of 24 right ones or 23 unmarked ones. The names were tuned on these same answers.

**The same check with Qwen 4 35B on npc** (28 Dec 2026, three rounds a side, new questions of kind gen; old is 95851364, new 84163e7a):

| Questions with a library note | Before | After | Sent back | Seconds each, before and after |
|---|---|---|---|---|
| The note is only the first step | 21 of 30 | 27 of 30 | 9 | 4.8, 7.0 |
| The note is enough | 45 of 45 | 45 of 45 | 6 | 3.6, 3.3 |

Of the 9, 7 turned from wrong to right and none from right to wrong. The 6 were sent back for nothing (a true name from
general knowledge, mostly the Moon and the Earth for "tidal lock"), at 1 to 3 s each. In one of the 2 that stayed wrong the model said it had looked the answer
up and had not; an answer goes back only once, so that stood.

**With Qwen 4 35B** (IQ3_XXS, Lamplight 58) on the owner's computer, 32 made-up questions, two passes of each side, old and new
alternating, on commit 24078381. A third pass didn't run: free memory ran low and the guard stopped the job.

| Questions | Before | After |
|---|---|---|
| The library has it | 10 of 16 | 16 of 16 |
| Only the web has it | 14 of 16 | 16 of 16 |
| Everyday questions, answered without looking anything up | 18 of 20 | 20 of 20 |
| Saved notes have it | 6 of 6 | 6 of 6 |
| Nobody has it, so it should say so | 6 of 6 | 6 of 6 |
| All | 54 of 64 | 64 of 64 |

Library questions took 5 s each on average, against 13. The two everyday misses before were one poem that looked things up
first; nothing here changes that, so it is likely luck. The library is small and its questions were written for this
change, so Models' 300 questions are the real judge.

**With a model**, LFM2.5 8B (4-bit) on 22 made-up questions through `lookup_trial`, once each. The library was tiny (13 entries) and the web had
nothing on the library questions, so this shows that the model uses what it is handed, not how often the right entry is found.

| Questions | Before | After |
|---|---|---|
| The library has it, the app's first look found nothing | 0 of 5 | 5 of 5 |
| The library has it, the first look found it | 3 of 3 | 3 of 3 |
| Only the web has it | 4 of 4 | 3 of 4 (*) |
| Saved notes have it | 2 of 2 | 2 of 2 |
| Everyday questions | 6 of 6 | 6 of 6 |
| Nobody has it, so it should say so | 2 of 2 | 2 of 2 |

(*) The fourth ran out of time while the computer was also compiling, and was right when asked again. The everyday questions
caused no lookup and no web search, before or after. The After column is the first version; three questions (web-6, lib-1,
lib-3) were asked again on the final code and all three were right.

Before, all five went to the web, up to six times, and two of them to `lookup`. Lightwell's map was beside every one of these messages.

26 more everyday questions (sums, spelling, rewording, small talk; once each, with both looks on) caused no lookup, no web
search and no answer sent back. Of four that only the user could answer, "What did I have for breakfast today?" was sent
back, for about 40 s here; that kind no longer is.

The switch, on one question the first look misses: with both looks on the answer came from the library, with `lookAgain`
false no entry was shown and the answer was a guess.

**With a big library and no model**: the same entries beside 241,787 Simple English Wikipedia articles, 28 searches and questions
(8 questions, 20 searches the model had really made). The right entry was among the 3 shown for 23. The first version, by plain word score, had 13; now
passages with a word that next to nothing else has come first (`library::search_near`). Four of the five misses ask for a pub as
"boozer", which shares no word with the entry: only Search by meaning finds that, and it is asked too when it is on.

## What is left

- Not yet checked in the app.
- Agreed with Models, 27 Dec 2026: this is off on both sides while the wording is tested, then gets its own run, on and off,
  on the wording that wins. Counted there: answers sent back, right "it isn't there" answers turned wrong, extra time.
- `says_unknown` knows English only.
- A confident wrong answer with no note beside the question isn't caught, nor one that is only a wrong number:
  nothing in it says to look. Reading the engine's own word odds is the
  way others do it ([FLARE](https://arxiv.org/abs/2305.06983)); it needs a cut-off measured for each model.
- Left out: naming the nearest entries beside every message that has no note. It would reach a confident wrong answer too, but it puts
  unrelated entries beside everyday questions, so it needs a test of its own first.
