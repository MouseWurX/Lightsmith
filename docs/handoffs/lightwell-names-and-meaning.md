# Handoff: other names, source numbers and search by meaning in Lightwell

Built 27 Dec 2026 on top of PR 213, now merged; main is merged in as of 28 Dec. That includes PR 216 (subjects and kinds of links). Three changes to what a lookup finds. No reply, note or tool wording changed, so
lessons made from them stay right.

## Code map locations

- `crates/brain/src/lightwell_names.rs`: the `names` table in `lightwell.db`, how a pack's list of names is split
  (`split`, `by_commas`), and which things a name opens (`things_called`); the `numbers` table for the sources' numbers (`things_numbered`).
- `crates/brain/src/lightwell.rs`: `facts_that_fit` (other names, `near` for facts found by meaning), `rows_meant`,
  `about_message_with`.
- `crates/brain/src/library_embed.rs`: `near_enough` (the cut-offs), `meant`, `meant_within`, `likely`.
- `crates/brain/src/library.rs`: `Asked::names_by_other`.
- `crates/brain/src/lightwell_tree.rs`: `Tree::known_as`, used by `find` when nothing has the name itself.

## Other names

"Mucoviscidosis" is listed in the facts as another name of Cystic Fibrosis, but lookup by table went by a thing's own
name, so the question got that one line and not the definition. Each listed name is now a row that opens the thing.

- A thing's own name always wins; an other name counts only where nothing in the packs that are on is called that.
- A name that one pack gives to two of its things ("protease") opens neither. One thing in each of up to three packs is
  fine.
- Names of five letters or fewer, all in capitals (CAT, REST), count only when written that way.
- One plain word must be at least half of what is asked, by rarity (`OTHER`): there is a brand called Letter.
- The line that lists the name comes with the answer, so the model can see why.
- A database made before this fills the table the first time it is opened. No pack needs building again.

## Source numbers

A model that saw "UniProt P06865" in a source asked for P06865 and got nothing, since only the `source` column holds it.
The `numbers` table, beside `names`, keeps each number of six characters or more with a capital and two digits
(P06865, CHEBI:59560, D000596). `things_numbered` gives all it is the source of, in the pack's order, so the protein comes
before its gene and the illness. In `lookup` with a bare number the protein's facts can fill the eight lines; `open` lists
all three. Bare digits (OMIM 272800) don't count.

## Search by meaning

Settings, Tools, Search by meaning was already there, but the note beside a message didn't use it, and `lookup` dropped
facts it found that shared no words with the question. Now both take facts and passages that are near enough.

- **Cut-offs**, for EmbeddingGemma 2 only: 0.75 for a one-line fact, 0.80 for a passage. Another model gets no such say
  until it is measured, and lookup goes on as before for it.
- **Order**: facts on the thing named, then at most three near by meaning, then those that share words. Passages: on the
  thing named, then near by meaning, then others. Three facts no longer push out a passage that is near by meaning.
- **Shared words, no shared meaning** (`likely`): a message's facts are all left out when the best of them is less than
  0.70 like it. "How do I return a parcel" got the largest parcel by volume. A question with a digit in it isn't checked,
  since codes and sums mean little to the model. This is only for the note, not for `lookup`.
  To score without it, set `UNLIKE` in `library_embed.rs` to -1.0; nothing else changes. Models scores it both ways.
- **Waiting**: a message waits 1.5 s at most for it, all its questions together. While the model loads after a start,
  messages go by words alone.
- It stays off until a model is named in Settings, because the model is a download.

## Measured

What the note beside a message holds, with the 29 packs on Hugging Face installed (1,232,402 facts). The 22 smaller packs
had a meaning index (EmbeddingGemma 2 Q8_0).

| Messages | Before | Now |
|---|---|---|
| 240 questions by a thing's other name: the asked-for fact is in the note | 38 | 238 |
| The same 240 by the thing's own name | 234 | 234 |
| 40 reworded questions the cut-off was set on: the right fact is in the note | 7 | 16 |
| 40 new reworded questions: the right fact is in the note | 6 | 30 |
| The same 40: it is in the first two | 4 | 21 |
| 80 unrelated messages the limits were set on: got a note | 20 | 10 |
| 40 new unrelated messages: got a note | 5 | 5 |
| 40 new questions about something in the packs: got a note | 38 | 39 |

Run again with PR 216 merged in: the counts are the same. In 11 of the 480 questions by name, lines after the first few
differ, since more links are made now.

The reworded questions were written by the same Claude that built this, from facts picked at random, so real ones may do
worse. Looking a message up took about 0.2 s before and 0.7 s now on four processor cores with the model loaded. The
model's server held about 0.6 GB with these packs. A Wikipedia index is far larger and adds its own.

## Left

- The first lookup after the update fills the tables of names and numbers from the facts, and waits for it: 7 s, once, with
  1,232,402 facts on four processor cores. The facts table itself is not rebuilt. PR 222 makes links again in the
  background; once it is merged, fill these the same way, with lookups going by own names until they are ready.
- Not checked in the app, nor on Lamplight: the scores used upstream llama.cpp on the processor.
- The passage cut-off is the Models project's, from Wikipedia. It was not measured again here, and how passages near by
  meaning sit beside facts was only tried with made-up packs.
- A pack's meaning index must be built (Settings, Knowledge library) before any of this is seen. Building all the
  smaller packs' 40,375 facts takes about an hour on four processor cores.
- The tuning questions and scripts are in the project files, not here. The judging questions stay with Models.
- On the 40 new unrelated messages the check for shared meaning gained nothing. Some of what stays is arguably on topic
  (a stripped screw gets the repair of a stripped thread), and one note is plainly wrong ("Explain this error in my build log").

## What failed

- A faster test build (link-time optimisation off, 16 codegen units, `opt-level` 2, rustc 1.100.1) of this code makes
  `mesh::tests::home_networks_read_from_each_systems_tool` fail: `parse_ipv4s`, which this doesn't touch, reads
  "192.168.1.10/24" five characters too early. Built with the release profile it passes, as does main built the fast way.
  It looks like a fault in the compiler's output, so check a surprising failure with the release profile.
- 0.80 for one-line facts: it kept 11 of the 25 right facts search by meaning had in its first two.
- Counting every listed name: "Letter" is a brand of levothyroxine, and a question about DNA letters opened it.
