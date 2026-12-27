# Handoff: Lightwell lookup and links

The owner's ask (20 Dec 2026): finish the system that serves Lightwell's facts to the model and the system that links
facts, working and on by default. Design (owner, 8 Dec 2026, see [knowledge-library.md](knowledge-library.md)):
SQLite for facts, the topic tree and links; tantivy stays for passages. Exact table hit first, then word and meaning
search, then links, 1 hop by default and 2 at most, a hop's fact must still match the question, about 5 to 10 fact
lines a question, exact hits first. Cross-links between packs wake only when both packs are installed.

## Code map locations

- `crates/brain/src/lightwell.rs` (row in [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md)): `relink`, `links_of`,
  `link_counts`, `facts_for`, `follow`, `search`, `get_status`.
- `crates/brain/src/knowledge.rs` `tool_answer`: how the model's `lookup` tool shows the lines.

## Where it stands

- **Links table** in `lightwell.db`, rebuilt whenever any facts pack or its `links.jsonl` changes (a stamp in table
  `meta`). Three kinds: `names` (a value is another thing's name), `mentions` (a value names a thing inside longer
  words; names under three characters, numbers and stop words never link), `given` (a pack's own
  `<pack>-facts/links.jsonl`, `{"from", "to", "why"}` a line, kept while the far end is missing and woken once a
  pack holding it is installed). Lookup skips a link when either end's pack is switched off.
- **Serving** (`facts_for`, called by `search`, which every lookup uses: the model's `lookup` tool, GET
  /api/knowledge, Lab challenge and dials runs): at most `MAX_FACTS` (8) lines, in this order: exact hits that match
  the question; facts that word and meaning search found in facts packs (so a question that never names the thing
  still reaches the table); linked facts from both, 1 hop (`HOPS`), each still matching the question; then the named
  things' other facts, so 30 unrelated properties of one thing never push out the answer. One change from the
  literal order: a named thing's facts that don't match the question come last instead of first. Passages from the
  other packs (up to `n`) follow; facts packs' own search hits are served only as fact lines, never twice.
- **The model sees** "From Lightwell (facts, best first):" with one line each, "(linked from X)" on linked lines and
  the source with its tree place, before "From the knowledge library:" passages.
- **Plugin facts once**: installed plugins' facts (TACCO's ships) are rows in packs `plugin-<id>` (the knowledge
  store thread's import). When Lightwell serves a ship's lines, the lookup tool leaves that ship's plugin shelf entry
  out, so the model gets it once.
- **Checking it**: GET /api/knowledge/lightwell gives `links` (waking now), `crossPack`, `nodeLinks` (the busiest
  links between tree nodes two levels deep), and with `?thing=Name` that thing's facts and links.
- On by default: lookup is on (`knowledgeLookup`), links and hops need no setting. No new setting.
- Tested with fakes: 9 lightwell tests (mentions, given links waking only with both packs on, order and cap, tool
  answer, word search reaching a fact without its name). Not checked in the app.

- **Every message is looked up by the app** (24 Dec 2026; the owner: "why do you have to prompt him to look up
  knowledge?"). On npc the model answered three of five questions from memory while the facts sat in the library. Now
  `lightwell::about_message` takes a message's questions (three at most, code and small talk left out), and what fits
  goes into the note just before the message (`knowledge::given`, called in `agent/live.rs`): up to 8 fact lines, and
  passages only with fewer than 3 facts or from a pack the message names. The system prompt doesn't change, so the
  server's cache holds. It costs 10 to 20 ms with 1.15 million facts; a pack still being indexed is waited on for 3 s,
  then the message goes on without it. The step shows as "Found N entries in the knowledge library". By words, and
  since 27 Dec by meaning where that is near enough ([lightwell-names-and-meaning.md](lightwell-names-and-meaning.md)).
  The `lookup` tool stays for more. Same setting, Look up knowledge.
  Pages looked up before come in the same note, after the packs and marked as quoted ([looked-up.md](looked-up.md)).
- **The overview** (GET /api/knowledge/lightwell) froze the whole app for 13 minutes on npc: its links were joined in SQL,
  the settings were read from disk for each one, and it ran on the front door's only thread. Now 2 s the first time and
  4 ms after, and every knowledge route but the tick box runs beside that thread (`may_wait`).
- **Order**: the longest name in the question wins ("prompt injection" isn't about Injections), a thing named in two
  words or more comes before what search found, and "TP53 gene" comes before "Tp53 gene (mouse)" unless mice are asked
  about. On the questions in [meaning-search.md](meaning-search.md): 470 of 480 facts (468 before), 53 of 55 related
  questions (51), 328 of 344 programs (same), 53 of 66 unrelated ones clean (54, with nine more packs installed).
- **A passage titled with the thing asked about** is found though the other words differ ("boiling point of tervane",
  "It boils at"; from the Models project's trial).
- **Code names and versions are whole** (24 Dec 2026, asked for by the Models project): the index has their parts only, so
  `SQLITE_MAX_COLUMN` found MIN/MAX pages and 3.45.1 stood above 3.45.0. `library::Whole` picks a question's names with an
  underscore and its version numbers (a number with one dot only after "version" or a capitalised name, so "2.5 atm" is an
  amount), searches for their parts in a row, and puts the passages and facts that hold them first, one in the title
  before one in the text. A code name in a title is enough for a passage to fit; a version isn't. Measured on 400 "when was
  X released" questions over the change logs of the crates we build with and 200 names from SQLite's source notes, beside
  15 packs, first five: versions 295 to 400, names 146 to 199; first of all: 151 to 390, 100 to 199. The 945 questions of
  [meaning-search.md](meaning-search.md) score as before. The rest are mostly `rand_core` above `rand` at the same version.
- **Dates, error numbers and what a question points back to** (24 Dec 2026, from the Models project's 800 lesson questions):
  `Whole` also holds dates ("15 April 2024" is "2024-04-15") and error numbers ("error 517" is "result code 517"). A title
  with the very version, date or number fits when the passage shares a word that says whose it is; a passage titled with
  another one never does; and the parts of a code name count for nothing in a passage without the name. "Thodaen Museum
  (Survey report)" is about the Thodaen Museum. A question with "it" or "they" is looked up with the sentence before it.
  Checked with a small pack for each question, 292 with the answer in it and the same 292 without. Right passage in the
  note: subject a sentence earlier 4 to 70 of 70, by date 8 to 36 of 36, by version 5 to 36 of 36, by error number 13 to
  30 of 30, both of two sources 21 to 40 of 40, by code name 39 of 40 as before. With no answer in the pack, the note is
  empty for 273 of 292 (229 before); most of the rest are passages that mention the version or name asked about.
- **More than two passages when the question needs them** (24 Dec 2026, from the Models project's second check): a note holds
  up to four. The best two, any other on a thing the question names (`Asked::is_on`: "compare A, B and C"), and one step on
  from a passage on such a thing to a passage titled with a name in it (`next_passages`), if that has a word of the question
  the first lacks. "That" points back too ("What is that code called?"). A passage with `#define NAME` comes before others
  that mention the name, and a long one is cut around it. On questions of the same kinds as theirs, before and now: error
  number in the sentence before 0 and 30 of 30, a constant in a long list 0 and 20 of 20, all of three things compared 0 and
  60 of 60, both pages of a two-step question 0 and 70 of 70. Six of the Models project's own such questions work too, one
  after a one-word name spelled like a program's, which next to nothing in the library has ("stechordb"), came to count as
  what a question is about. The 945 older questions score the same, with as many entries
  given; a lookup takes about a tenth longer.
- **Names and word forms** (24 Dec 2026, from the Models project's third check): the next page's name is matched against
  the library's own titles (`titles_in`), since a capital doesn't say where a name ends ("Stizinda cureskii"), and a word
  it adds is compared without its ending ("open", "opened"; "how high", "height": `root`, `SAME`). A passage titled with the
  name the question is about, one that `FEW` passages have, fits whatever other words it uses (`on_rare_name`). On packs of
  one question each: two-step questions with such names 0 and 40 of 40, a short fact asked for in other words 0 and 80
  of 80. The 945 older questions score the same. With endings ignored in the fit check too, 4 more of the 66 unrelated
  questions got something, so it keeps its own rule. Leaving out passages that don't mention the thing asked about was tried to
  shorten notes: it lost 25 of 307 programs and saved under 1%.
- **Another of the family is not the one asked about** (24 Dec 2026, from the Models project's fourth check): asked about
  "Sogith 60", a passage titled "Sogith 62" is left out (`Asked::twin`), and so is a fact about it, unless it speaks of
  Sogith 60 too or the question has 62 as well. The word before the number must be a name: with a capital past a sentence's
  start, or one that next to nothing in the library has. 3 and 3.14 are one. On 200 questions about alloys, probes, cups
  by year, tractor models and isotopes with only siblings in the pack, notes given fell from 127 to 0; with the right
  entry there, 200 of 200 still find it. Names with an initial or "Co." are no longer cut in two (`shortens`: 0 to 30 and 4
  to 30 of 30), and a title of four words or more said word for word is a match ("I Do Not Come to You By Chance").
- **Joined with looked-up pages** (24 Dec 2026): the check that a passage shares a named thing with the message
  (`looked_up::shares_a_thing`) runs in `about_message` on what the search found, before the next page is looked for. It ran
  on the finished note, where it dropped every second page: the Models project's two-step questions fell from 85 to 70 of 92.

## Next step

- Checked on npc, 24 Dec 2026: four questions looked up unasked and answered right, none looked up for "thanks, that
  worked". Not yet checked there: code names and versions.

- Check in the app with a real facts pack (techniques pack on npc, or TACCO's facts once the knowledge store thread
  imports plugin facts as `plugin-<id>` packs): ask a question that needs one hop and read the tool answer.
- Built on PR 116's branch (main merged, Bob PR 493 port, plugin facts import, 20 Dec); merge into it, then main.
- The model following links and browsing itself is built: [lightwell-browse.md](lightwell-browse.md).
- Not built: a "creative" mode with longer hops (an
  idea, not approved).

## What failed

Nothing so far.
