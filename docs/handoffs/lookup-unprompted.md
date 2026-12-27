# Handoff: Lightwell used without being told

The owner asked on 27 Dec 2026 how to get models to use Lightwell more often without training them. Before this, the app looked
every message up itself ([lightwell-lookup.md](lightwell-lookup.md)), but only by the message's own words, once. Models called
`lookup` in 7 of 150 runs of the Models project's last test, and 11 of its 17 wrong answers had no note and no tool call.

## Code map locations

- `crates/brain/src/lightwell_again.rs`: both new looks and their words.
- `crates/brain/src/agent/live.rs`: `look_up` (web searches), `look_again`, `shelf_given` (what the turn was given already).
- `crates/brain/src/agent/flow.rs` `check_reply`, `crates/brain/src/agent/guards.rs` `says_unknown`.

## How it works

The rule behind both: don't ask the model to remember the library, look for it.

1. **A web search is a lookup too** (`beside_search`). Models go to the web unasked far more often than to `lookup`, and their
   search has other words than the question. The packs are searched with those words, by the same fit check as for a message,
   and up to 3 entries go under the results. When the web had nothing, the 3 nearest are shown, and called only near.
2. **"I don't know" is checked before it is given** (`after_unknown`). When an answer to a question says it doesn't know, the
   app sends it back once with the 3 nearest entries, and says to call `lookup` or `web_search`, whichever wasn't used
   this turn. The next answer takes the first one's place. Nothing is sent back when both were used, or when the message asks
   nothing. A question with "my", "I" or "our" in it is not sent to the web.
   It comes before "You now have every tool ...", which loaded every tool and read the whole prompt again.

Each entry is given once a turn. No new setting: both follow Look up knowledge, and the second still points to the web when
that is off. Not for another device's jobs. A cloud chat head isn't sent back, since each ask costs money.

The tool's description, its replies and the note beside a message are word for word as before.

## New words the model sees

Under web results:

    The user's knowledge library was searched for this too. Use what answers the question, and name the source:

Under a web search that found nothing:

    The web had nothing on it. These entries in the user's knowledge library come nearest to the search. They may be about something else, so use one only if it answers the question:

After "I don't know", with entries:

    You said you don't know, but not every place was looked in. These entries in the user's knowledge library come nearest to the question. They may be about something else:
    (entries)
    If one of them answers it, answer from it and name the source. If not, call lookup with other words for it, or web_search. Then write your whole answer again: it replaces your last one. If nothing has it, say so in a line.

With none: `... looked in. Before you say so, call lookup with other words for it, or web_search. Then write ...`. Only the
tools not used yet are named.

## Measured

Being measured on 22 made-up questions with LFM2.5 8B (4-bit) through `lookup_trial`; the counts go here.

## What is left

- Not yet checked in the app.
- The same questions on Qwen 4 on a real computer.
- `says_unknown` knows English only.
- A wrong answer given with confidence isn't caught: nothing in it says to look. Reading the engine's own word odds is the
  way others do it ([FLARE](https://arxiv.org/abs/2305.06983)); it needs a cut-off measured for each model.
- Left out: naming the nearest entries beside every message that has no note. It would reach a confident wrong answer too, but it puts
  unrelated entries beside everyday questions, so it needs a test of its own first.
