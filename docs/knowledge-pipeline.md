# Knowledge pipeline: from a file to a Lightwell fact

How a passage becomes a fact you can look up, and the corrections planned for it. The how-to for running a digest
is [lightwell-digest.md](lightwell-digest.md); this page is what happens inside.

## The steps today

1. **Read the file.** PDFs go through the built-in Rust reader (`pdf-extract`, `brain/src/library_get.rs`). Text,
   EPUB and the other formats are read as they are. Nothing has to be installed. The file is cut into passages
   (`brain/src/library.rs`).
2. **Read the passage.** A brain reads each passage with the reading rules in the `extract-facts` skill
   (`brain/skills/extract-facts.md`), with thinking off. It writes one fact a line: thing, property, value and unit
   (`brain/src/library_facts.rs`). On this computer it reads 4 passages at once by default, and a whole run can
   resume after a stop.
3. **Store it.** `facts.jsonl` and `conflicts.jsonl` (facts whose sources disagree) go in
   `<library>/<pack>-facts/`. Lightwell (`<library>/lightwell.db`, `brain/src/lightwell.rs`) picks them up with each
   fact's place in the topic tree.
4. **Sort it** (optional, Lab > Build > Sort into knowledge, `brain/src/lightwell_sort.rs`). Duplicates are merged
   with every source kept, and things are filed into Topic > Category > Subcategory > Section.
5. **Look it up.** Exact thing hits come first, then links (1 hop, 2 at most, each must still match the question),
   at most 8 lines. Word and meaning search over the packs follows.

## Corrections planned (the 11 Dec knowledge pipeline correction)

The owner sent a correction for the pipeline on 11 Dec 2026. Bob builds it first. Lightsmith ports Bob's version
once it lands, on by default. The plan:

- **Passage checks before reading.** These catch text a PDF reader mangled:
  - `stripped_math`: an equation with its symbols dropped ("E m c 2");
  - `orphan_fragment`: too few words to state anything ("Fig. 3");
  - `superscript_soup`: exponents and footnote marks run into the text ("10 34", "shown12 that");
  - `needs_ocr`: a scanned page with no text.

  Together they give a `passage_quality` score from 0 to 1. A bad passage is not read.
- **A rejects log.** Every passage not read goes to `rejects.jsonl` in the facts pack, with its reasons.
- **A quality score on every fact**, stored in Lightwell as `quality REAL DEFAULT 1.0`, so older packs count as full
  quality. Lookup ranks facts from damaged text lower.
- **Reading rules v2.** A `scope` field says when a fact holds ("at sea level", "in water"), so facts for different
  conditions don't look like conflicts. Maths the text has mangled is skipped, not guessed.
- **A golden fidelity test with a 90% gate.** Before scaling up, the brain reads passages whose facts are known and
  must get 90% of them right.
- **Pinned PDF tools.** Bob pins docling, pypdfium2 and rapidocr. Lightsmith reads PDFs with its own Rust reader and
  uses none of them, so there is nothing to pin. OCR for scanned pages is still to come.

A first Lightsmith draft of these corrections was written before the owner chose to wait for Bob. It is kept outside
the repo as a starting point for the port. All thresholds are unproven in our lab, as we have yet to test them.
