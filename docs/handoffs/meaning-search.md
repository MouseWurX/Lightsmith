# Handoff: search by meaning and big packs

From Models' work with a pack of 299,663 theorems (handoffs issue 115, 23 Dec 2026): the embedding server's sizes, a build
that starts over when stopped, and unrelated packs crowding a question out.

## Code map locations

- `crates/brain/src/library_embed.rs`: `build` (resume, skipped pieces), `Live` (turns on the one server), `stopped_at`.
- `crates/brain/src/engine/args.rs` `for_vectors`; `engine/mod.rs` `with_file`; `engine/gguf.rs` `pooling`.
- `crates/brain/src/library.rs` `AllPacks`, `search`; `crates/ui/src/panels.rs` (Continue meaning index).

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

## Left

- Check in the app: pick `nomic-embed-text` in Search by meaning, build a pack's index, close the app part way, continue.
- Not tried on Lamplight itself, on Windows, or with the 299,663 theorems.
- A build uses the launcher's usual processor threads, and memory's own lookups wait their turn behind each batch.
