# Handoff: going through Lightwell by its tree and links

The owner asked for two things on 26 Dec 2026: that the model can follow the links between facts itself, step by step, and
that it can "see the whole tree of knowledge and access anything he wants too" without reading hundreds of thousands of
tokens. Both are actions of the one `lookup` tool. The words and look of the replies are shared with Bob (handoffs issue
156, with Models' three changes), since one set of lessons teaches both.

## Code map locations

- `crates/brain/src/lightwell_tree.rs`: the tree of every pack, its file, and what a path leads to.
- `crates/brain/src/lightwell_browse.rs`: the actions, a turn's walk along links (`Trail`), the map (`note`), and the
  shrinking of old replies (`shrink`).
- `crates/brain/src/agent/tools.rs` `lookup_tool`, `run_tools.rs` (the `lookup` arm), `live.rs` (the map in the turn note),
  `flow.rs` `shrink_lookups`.
- `crates/brain/examples/library_pack.rs`: `call` answers a lookup with no model, `note` shows the map.

## The tool

| `action` | Other arguments | Reply |
|---|---|---|
| left out | `query` | What it was before, then up to 5 links from what it found |
| `map` | `offset` | Every pack with its top branches, under the subjects, 20 packs a page |
| `browse` | `path`, `offset` | A subject's packs; or a branch's branches, then its items, 20 rows a page |
| `search` | `query`, `path` if inside a branch, `offset` | Items with their whole paths and the fact or sentence that matches, 10 a page. `Found for "..."` only when an item listed has every word, counting its path, facts and text; if none has, `Nothing has all of "..." in <path>. Nearest:`, and `Nearest to "..."` on later pages. When only near ones are found, up to 5 items, those the words name first |
| `open` | `path`, `offset`, `query` to put matching facts first | A thing's facts, 8 a page; an article's opening passage and list of parts (`7-11: History` when they share a heading), then one passage a call. The first page ends with up to 5 links |
| `related` | `path`, `offset`, `query` with a kind of link | What is next to it in its branch, and its links both ways, 10 a page; with a kind, the things linked that way |

- An address is the readable path, `Pack > Branch > Item`. A bare name works when one item has it. A path that isn't there
  gives the nearest branch that is, or `Items it names:` when part of it is an item's name ("Lorgul county"). When it still
  names one thing, that is shown under the line `There is no "...". The nearest to it:`.
- Pages end `(More: call again with offset N.)`; past the end is `No more (after the first N).`
- The map goes beside each message by itself, late in the turn note so the prompt cache holds: 1,200 characters at most, not
  for small talk, a guest, or with no pack on.
- The two newest lookup replies stay whole. Once the older ones pass 7,000 characters together, each becomes a line such as
  `(Looked at A > B, offset 20. The same call shows it again.)`, and the repeat guard lets the same call run again.
- Links are headed `Links:` everywhere. A reason the pack gives ("grew up in") is shown over "named here". What an item names
  comes before what names it. A text names an item only by the item's full name, as written (never a section's heading, and
  not "nation" for "Nation (novel)"), and "names it" keeps to capitals, so RADIUS doesn't list Bohr radius.
- Links that fit the user's question come first, five of them, then `(+N more: related)`. No count ends a walk and nothing
  opened is held back ([no-hobbles.md](../no-hobbles.md); Models and Bob asked for the same). What keeps a long walk on the
  subject: every opened page, and every 5th lookup of a turn, ends `(The question: ...)`, the last 200 characters of it, and from the 40th on each ends `(You have looked at 40
  places. Answer with what you have, or say what is missing.)`. The app's own lookup beside a message is still held to one
  link and to what matches (the owner, 8 Dec 2026).

## Subjects

Added 27 Dec 2026 on top of PR 213. A model could not see which packs belong together, and one name used by hundreds of
facts lost all its links.

- **A subject is a heading, not a level.** It is the first part of the places a pack's facts carry ("Medicine > Salves").
  Every path stays `Pack > Branch > Item`, so nothing learned before is wrong. A pack with several subjects (3 at most, and
  no `tree.jsonl`) is listed once under each, as `Pack > Medicine`. Packs that carry no subject come last, under
  `Other packs:`. With fewer than two subjects there are no headings and the map looks as it did.
- **A subject works as a path** in `browse` and `search`: `Medicine`, or `Medicine > Pack > Branch`. A pack of the same name wins.
- **A browse that also names a thing in that branch as `query`** answers as a search there. A small model did this, got the bare
  list of branches twice and took the thing for missing.
- **The map beside a message** is grouped the same way. When the packs don't fit in 1,200 characters it has one line a
  subject with the packs' names, then only `- Subjects, each a path to browse: ...`.
- **`search`** keeps its order, the best first, with no headings: sorted under subjects, the best find moved down the list (Models). When
  more were found than shown, a last line names up to 3 places that hold at least 5 of them.
- **Links to a busy name.** Only a value that is the name and nothing more ("part of: Cytoplasm") is sure to mean it. Those
  are always kept; past 300 they are kind `busy`, which the app's own lookup doesn't follow. A name inside a longer text is still
  dropped past 300 uses. A thing with more than 50 such links shows their kinds with counts, and
  `related` with a kind as `query` lists them. A kind the thing doesn't have is said, with the kinds it has; one of its own
  facts of that name is given instead.
- **One source doesn't disagree with itself.** "sources disagree" is said only when the values come from different sources. A
  plain lookup and the note beside a message follow this too since the commit after the judged one (0975c39b).
- **No worked example** in the tool's description. One was tried (two calls for a two-step question) and left out: it gave no more right
  answers in either test below.

`lightwell.db` links and `lightwell-tree.db` are built again once after the update, by themselves.

The links are made again in the background (`remake_beside`), and lookups use the old ones until then. Before, the first
message after the update waited for it all: on 25 real packs (4 cores, no link-time optimisation) 68 seconds, with no facts
found; now 0.1 seconds, facts included, and no lookup during the rebuild took over 0.13 seconds. A new or changed pack still
makes its links before a lookup answers, since old links would point at the wrong rows, but a message waits at most 3 seconds
for the facts and 3 for the map.

On 56 real packs (29 subjects; 4 cores, optimisation level 1): that rebuild took 2.5 minutes, then the map beside a
message 60 ms, opening a thing 32 to 62 ms, a search 16 to 275 ms. Cytoplasm, which had no links, lists its kinds.

Where the ideas come from: showing kinds of links first, Search-on-Graph ([arXiv 2510.08825](https://arxiv.org/abs/2510.08825));
naming the places in the tree that hold many finds, RIT-RAG ([2610.11370](https://arxiv.org/abs/2610.11370)); a small map to walk from,
Corpus2Skill ([2604.14572](https://arxiv.org/abs/2604.14572)). No code was taken.

That any of this gives more right answers is not shown: two tests below found no more right answers, but fewer lookups and quicker answers.

## A pack's tree

`<pack>/tree.jsonl`, all keys but `path` and `thing` optional:

    {"path": "Elements > Metals", "about": "metals and alloys", "order": 1}
    {"thing": "Iron", "id": "wp-14734", "path": "Elements > Metals", "also": ["Materials"], "summary": "a common metal"}

`"passages": [ids]` lists an article's passages where their ids don't say whose they are, and comes before `id`. A line
with neither is matched by name, capitals first. Items stay in the file's order. `id` is for articles: its passages are `<id>-0`, `<id>-1` and so on with no gap. When every line for a thing in a
pack of articles has an `id` or `passages`, the passages aren't read, so an article the file leaves out is only found by words. Otherwise
what the file leaves out goes under Other, a line for a thing the pack doesn't
have is dropped, and levels past the fifth are folded into it. Without the file, facts sort by the places they carry and
passages by their topic and the "Book > Chapter" of their titles.

A pack of articles may have a `links.jsonl` too, as packs of facts do: `{"from", "to", "why"}` a line.

The tree is `lightwell-tree.db` beside `lightwell.db`: built in the background when a pack is new or changed, safe to delete.

## Measured

On 9 packs of 1.15 million facts and 290,000 things, 4 cores, a build at optimisation level 1: the tree took 5.6 s once
(75 MB), then the map 1 to 2 ms, a branch 1 to 3 ms, opening a thing 22 ms, a search 4 to 71 ms.

On 12,500 Simple English Wikipedia articles with their sections (144,162 passages), opening 303 of them: "named here" links
whose item isn't named in the text went from 501 of 1,047 to 1 of 776, once links stopped coming from section headings.
An open took 13 ms in the middle and 39 ms at most (4 cores, optimisation level 1).

## What is left

- Not yet checked in the app.
- The Subjects part on Qwen 4 (WICK-3-R, a real computer, 28 Dec 2026, commit 0975c39b), 33 made-up questions three times each:
  old wording 88 of 99 right, new 89, new without the worked example 85. **No gain is shown**, and no harm; these gaps can be chance (on
  the two- to four-step questions the example's gap is 27 against 23 of 30, p = 0.3).
- What the run did show: of 207 answers about the library, 19 were wrong, and in 18 of those the model had looked nothing
  up and made the answer up, though 13 of them had the app's note with the first fact beside the question. Once it made a
  lookup it was right 188 times of 189. So the next gain is in getting the first lookup made, not in the replies' words.
- Models then ran 360 questions on each of the three versions (Qwen 4, Lamplight 58, 28 Dec 2026): all equally right. The new wording got
  there with fewer lookups: 2.75 a question against 4.03 with the old (2.93 without the example), 177 tokens written against 292,
  5.9 s against 7.5 s. Answers with no lookup were rare there (0 to 2 of 300).
- **The words are fixed as version 2** from here. Lessons copy them, so a change goes to Models and Bob first and gets a new number.
- Tried with LFM2.5 8B (4-bit) on this set's two hardest kinds of question, once each, before the last fix: both wrong. In one it stopped a
  step short because of the browse fault that is now fixed. In the other the answer was one of 61 things with the same link,
  and a search showed ten of the common kind and none of the rare one. If Qwen 4 misses it too, let the last line of a search name
  the subjects that aren't shown.
  Asked again after the fix, the first question was wrong too: it wandered to the web and never used the fixed path, so that
  model says little about this set. PR 217 (other names) overlaps in `lightwell.rs` and `MAP.md`: whoever is second merges.
- Not built: other names of a thing leading to it (a separate change, "names" in `lightwell.db`), and the app following
  more than one link itself.
- Whether the note beside a message should end with the same `Links:` list (names only) is being tested on 26 made-up
  questions, three ways: no list, `Links:`, and a longer heading. The code is ready but not in: it goes in only if it helps
  and doesn't cause lookups where one fact is enough. `"beside": "no links"` in a trial case hides the list
  ([lookup-trial.md](../lookup-trial.md)).
- Seen with Qwen3.5-4B on the three-step questions, too few to count: after one or two right lookups it searches the web for
  a name the library has ("Kelvane mayor"). Next step if larger models do it too: let an empty web search say that the
  library has an item of that name. Failed runs before the fixes here came from replies that hid the way on: "Nothing found"
  for a search with one word too many, "Lorgul county" not finding Lorgul, and a search line with half of a short text.
- That a model finds things faster or more often this way is unproven in our lab, as we have yet to test it on more than the
  cases above. Models' lessons are to teach it.
- A tree for 274,114 Wikipedia articles (Models) hasn't been read here yet.
- From a check on a real computer the same day (18 packs, 10 of 12 questions right): a question that said "in Lightwell"
  got nothing, since no passage has that word (fixed). A question that names a fact's source, "Army automotive manual
  thermostat rating" for a fact from Army TM 9-8000, got "Nothing found" too. In the npc check of 26 Dec 2026 that cost
  Qwen 4 the two-car question in 3 of 3 passes with the new note layout. Now `library.rs` `Asked::fits_past_its_source`
  sets aside words that only the source or the pack's name has, if two words of the question are the passage's own.
- From the same check: a lookup that is a thing's name and nothing more ("sapropterin") gave facts of things named after it
  before the thing's own "kind of". Now up to five of its own facts come first (`lightwell.rs` `NAMED_ALONE`).
- A plain lookup that finds nothing now names the nearest items in a search's own words, `Nothing has all of "...".
  Nearest:`, then says to try once with fewer words (`lightwell_browse::nothing`; the wording is Models'). One word shared
  of three or more isn't near. A lookup that is only a thing's name ends `(+N more: open X)` when not all its facts fit.
- Checked on 13 packs of about 1.15 million facts: both questions above find their fact, and 38 questions about nothing in
  the library get the same facts as before (30 of them none). An invented car is still shown real cars as the nearest. Not
  yet run with a model when this was written; the next points were.
- With Qwen 4 (WICK-3-R) on a real computer, 8 questions of two facts each, asked 8 times: 61 and 57 of 64 right in two
  runs with the changes above, 55 of 64 without, so part of the gap may be chance. No answer used a wrong item from a
  "Nearest" list. On Models' ten made-up questions that need three or four facts in a row, without the changes: 37 of 40.
- 7 of the 10 misses were one question: "Arabidopsis zinc finger protein WIP4 length amino acids" gave facts about amino
  acids. A thing whose whole name is in the question, in any order, now comes before a shorter name in it
  (`facts_that_fit`). Run again with Qwen 4 after it (c5f86bde): that question 8 of 8, all eight 59 of 64, Models' ten
  39 of 40.
- In those ten questions Qwen 4 twice took what a search line left out as not in the library ("no elevation is given").
  Now a line that holds only part of a text ends `...`, and a list with any such line, or with an item of more facts than
  the one shown, ends `(These are excerpts. Open an item to see all of it.)`. In a search, items the words name in full
  come first. Asked for by Models; in the same run.
- A search for something a known item lacks ("sapropterin service interval") used to say `Found for`, though nothing had
  the interval. Now the heading looks at everything the listed items hold (`View::any_has_all`; of a long article, its
  first 60 passages). Models' check of 150 such searches: 146 now say nothing has all of it, from 0; all 450 searches
  whose answer is there still say `Found for`. Not yet run with a model.
