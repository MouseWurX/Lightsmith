# Handoff: search by meaning and big packs

From Models' work with a pack of 299,663 theorems (handoffs issue 115, 23 Dec 2026): the embedding server's sizes, a build
that starts over when stopped, and unrelated packs crowding a question out.

## Code map locations

- `crates/brain/src/library_embed.rs`: `build` (resume, skipped pieces), `Live` (turns on the one server), `stopped_at`.
- `crates/brain/src/engine/args.rs` `for_vectors`; `engine/mod.rs` `with_file`; `engine/gguf.rs` `pooling`.
- `crates/brain/src/library.rs` `AllPacks`, `Asked` (whether a passage is about the question), `search`;
  `crates/brain/src/lightwell.rs` `facts_that_fit`; `crates/ui/src/panels.rs` (Continue meaning index).

## What was wrong

- **It never started.** `start_embed` looked a model up only in the engine's own list, so a file path or a name from Get
  models failed with "I can't find the model files". This also kept memory's search by meaning on words alone.
- **Long pieces.** With the default physical batch of 512 tokens, nomic-embed-text answers 500 to a piece of 1,129 tokens
  and its whole batch of 32 fails. Qwen3-Embedding pools the last token, so the engine splits its pieces and it did not
  fail. Both ran with one slot and the chat's 32k memory.
- **Scores.** Each pack scored words by its own counts. A word rare in an unrelated pack outscored the right pack.

## Measured

Upstream llama.cpp b12418 (Lamplight 50 is b12359), 4 cores, 32 short pieces, processor only:

| Model | Before | Now |
|---|---|---|
| Qwen3-Embedding-0.6B Q8_0 | 11 s, 4.5 GB | 6 s, 1.8 GB |
| nomic-embed-text-v1.5 Q8_0 | 3.0 s, 0.2 GB | 1.4 s, 0.35 GB |

Models' own settings (`-b 4096 -ub 4096 -np 16`, 4,096 tokens a slot) took 8.2 GB here with Qwen's model.

"How do I cut experts out of a mixture model without losing quality", over UniProt, MeSH, ChEBI, USDA and 5,191 passages
of our own notes: none of the top six keyword matches were about it before, all six are now. No limit per pack was
needed, and one would hide good answers when a single pack holds them all.

A build killed part way carried on from its last batch and gave the same ids; 4 of 323,328 numbers differed by one step
from a build made in one go, which is rounding.

## A question about nothing in the library gets nothing

A search always has a best passage. With many packs on, "how do I train my dog to sit" got medical facts, and questions
about everyday things got passages of code. Each of the question's words now weighs as much as it is rare over all the
packs, and a passage must cover 60% of that weight (`SHARE`), or a large amount of it for a long message (`PLENTY`). It
is also enough that the question names the pack, or holds a code such as TP53 that the passage has. A fact reached
through a name or a link passes the same check, or its name is a fair part of the question (`NAMED`). No pack is
treated specially, and there is no setting.

Tried on UniProt, MeSH, ChEBI, USDA, our own mathematics and computing facts, the Rattle pack and our notes together,
with questions written for this:

| Questions | Before | Now |
|---|---|---|
| 66 about nothing in the library: got nothing | 2 | 54 |
| 55 about something in it: got something from the right pack | 53 | 51 |
| 344 Rattle programs by name: found | 328 | 328 |
| 480 facts by name: found | 462 | 468 |

"The right pack" is all that was checked for the 55, not whether the fact answers the question. The limits were set on
these same questions, so expect somewhat worse on others.

Later changes and their counts are in [lightwell-lookup.md](lightwell-lookup.md).

Still wrong: a word with two meanings ("tie a tie" finds the TIE receptors; "good names for a cat" finds the names of
the species), and a few questions whose everyday words are all in our notes. Lost: "what does hemoglobin attach to",
"what diseases are caused by mutations in CFTR", and a long message about a smoothie's protein.

## Millions of passages, and EmbeddingGemma

Models plans a pack of all of English Wikipedia (handoffs issue 119), with EmbeddingGemma 2 and about nine million
vectors, made on another computer.

- **Words the model expects** (`agent/meaning.rs` `as_titled`, `as_query`), from Google's model card: a passage is
  `title: {title} | text: {text}`, with `none` for no title, and a question is `task: search result | query: {question}`.
  Changing them means making every vector again.
- **256 numbers a vector**, the first 256 scaled to length 1 again (`stored`). The card gives an English score of 67.78,
  against 68.46 for all 768. An index with all 768 is still read.
- **The model's name** in about.json can differ from Settings by folder, ending and compression (`same_model`).
- **Speed**: `nearest` compares on every thread and keeps only the best. On 4 cores with made-up vectors, 2 million of
  768 numbers took 0.25 to 0.35 s (Models timed about 3 s before, on another machine), and 9 million of 256 took 0.44 to
  0.49 s, 3 s to load once, and 2.5 GB of memory.
- **Kiwix's line** "This article is issued from Wikipedia..." is left out of ZIM imports (`without_kiwix_line`). Packs
  already made keep it until they are made again.

Tried with EmbeddingGemma 2 Q8_0 on llama.cpp b12418 and five small passages: each of five questions found its own, with
768 and with 256 numbers. Not tried on Lamplight, or with real Wikipedia vectors.

`build` still reads a whole pack into memory first, which nine million passages would not fit on most computers. An
index made elsewhere isn't affected.

## Left

- **Unrelated questions with a meaning index.** The check above is on words. Search by meaning still gives the nearest
  passages whatever the question, and needs its own limit, measured for each embedding model.

- Check in the app: pick `nomic-embed-text` in Search by meaning, build a pack's index, close the app part way, continue.
- Not tried on Lamplight itself, on Windows, or with the 299,663 theorems.
- A build uses the launcher's usual processor threads, and memory's own lookups wait their turn behind each batch.
