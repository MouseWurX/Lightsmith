# Handoff: Rattle in Lightwell

The ask (Models project, 23 Dec 2026): Rattle, Anthropic's Rust-like proof language, and AnTT, the proof assistant under
it, as a Lightwell pack, with whole programs coming back whole from a lookup.

## Code map locations

- `crates/brain/tools/rattle/`: `rattle_pack.py` (checkout to pack lines), `test_rattle_pack.py`.
- `crates/brain/examples/library_pack.rs`: builds any pack from lines, and shows what a lookup gives a model.
- `crates/brain/src/knowledge.rs` `parse_piece`, used by `library::build`.

## Making the pack again

    git clone https://github.com/anthropics/rattle <checkout>, then git checkout <commit>
    python3 -I rattle_pack.py <checkout> <out>
    cargo run --release -p lightsmith-brain --example library_pack -- build <library> <pack.json> <out>/pieces.jsonl

Then copy `<out>`'s notices/, programs.tsv and left-out.txt into `<library>/rattle/`. Nothing in the checkout is run.

## What was wrong

A pack built from a file of lines (`library::build`, POST /api/knowledge/packs/import) had every text cut at 1,200
characters without a word, through whatever stood there. Only a plugin's facts are cut now.

## How it is cut

- A program that fits 12,000 characters is one piece: build file, code, contracts, specs, proofs. A longer one keeps its
  code and specs in one piece where those fit; its other files are pieces of their own.
- A file is cut only between top-level items, or between the members of a long one. The builder puts every file together
  again from its pieces and stops if one character differs. A long data table repeats its first lines, as on a page.
- Code that is wrong on purpose (the compiler's refusal tests) says so in its first line.

## The pack

Commit 3237c1496bb7566637d2bacf51c67d8c984d4e56: 18,040 pieces, 34 MB. 155 complete example programs (118 in one piece,
26 with code and contracts in one piece and proofs apart, 11 file by file), and 188 complete test programs. One more,
`examples/exprc/cli`, needs parts of the compiler, which is left out. programs.tsv lists them all.
It isn't in this repository; ask the owner where it is kept.

## Checked

With search as in PR 189, asking for each of the 344 programs by name gave its piece among the five passages for 341;
`allowing`, `allowing/library` and `elaboration/destructors` lose to siblings with the same words. Every one-piece program
in those answers matched the source files byte for byte. Some 25 plain questions were read by eye.

## Known limits

- Whether the programs build or prove is Anthropic's word: nothing was run.
- One answer can be long (up to about 40,000 characters when five whole programs match).
- A question about something else no longer gets Rattle passages just because no other pack has better ones
  ([meaning-search.md](meaning-search.md)). One that shares the pack's words still can ("vector space basis" and Rattle's
  vectors, not tried again since).
- "Write a function that returns the maximum" does not find the guide's `max`; "Rattle max function" does.

Next step: unpack it into `<home>/knowledge` on a real machine and ask in the app. Not yet checked there.
