# How the knowledge pipeline works

For builders. How to run a digest is in [lightwell-digest.md](lightwell-digest.md). This page follows Bob's
`docs/knowledge-pipeline.md` (Bob PR 493, 13 Dec 2026), ported to Lightsmith's names and code.

## 1. Reading files into passages (`crates/brain/src/library_get.rs`, `crates/brain/src/library.rs`)

- **Web pages and books** (HTML, EPUB, CNXML, Kiwix) give their equations as LaTeX (`page_html.rs`, `mathml.rs`).
- **PDFs** are read by Lightsmith's own Rust reader (`pdf_layout.rs`), so nothing has to be installed. Powers, indexes and
  tables come back; a matrix or a sum with limits is marked `[equation not readable in this PDF]`. When GLM-OCR and
  PaddleOCR-VL 1.6 are both downloaded, they read the marked ones from a picture of the page, and a reading is kept only
  when both agree and it matches what the PDF stores there (`equation_reader.rs`). Bob reads
  PDFs with Docling and pins docling, pypdfium2 and rapidocr. Lightsmith uses none of them, so it has nothing to pin.
  Bob's OCR pass for damaged pages has no Lightsmith reader yet.
- **Passages** are cut by `page_pieces::pieces`, never inside an equation, table, proof or code block. Each one gets a **quality** score, from 1 (clean) down to 0. The score
  comes from `passage_quality::passage_quality`, which runs the same checks as Bob's `passageQuality()`:
  - **garbled**: control or private-use characters, or almost nothing readable;
  - **stripped maths**: three or more maths words ("where", "hence", "given by") in 200 characters or more, but no
    formula;
  - **orphan fragment**: a line cut off just before a heading;
  - **superscript soup**: two or more superscript digits in a row, except a power of ten or a unit's (m⁻³).

## 2. Reading passages into facts (`crates/brain/src/library_facts.rs`)

- A whole run starts its own server on this computer, reads 4 passages at once (8 at most), keeps a checkpoint and
  resumes after a stop. The rented endpoint runs it too.
- **The prompt** is `FORMAT` + the `extract-facts` skill (`crates/brain/skills/extract-facts.md`, rules v2) + the passage.
  - Every condition goes in `scope`, physical ("at 25 C") or logical ("for finite groups").
  - A damaged number or formula is skipped, never guessed.
  - Copy exactly, and never fill anything in from memory.
- **Checks on every fact** (`check_fact`, Bob's `checkFact()`):
  - It must stand alone: no pronoun or document label ("Chapter 3", "Exercise 7.4.7(a)") as its thing.
  - Every number and capitalised name in it must be in the passage (Bob's `quoteCheck()`).
  - Signs, formulas, marked symbols (C++, Na+) and short units must match too (`fact_keys::not_in`).
  - A fact that fails goes to the pack's `rejects.jsonl` with its passage and its reason.
- **Before a whole pack**, the brain must read a golden set of twelve passages with 27 known facts and get 90% right
  (`facts_fidelity.rs`, `golden_facts.jsonl`). This is Lightsmith's automatic check, and it has no Bob equivalent.

- **A trial** (200 passages) writes `<pack>-trial-facts`, so it never replaces a whole pack's facts.

## 3. Writing the pack (`library_facts::finish`)

The pack is written to `<library>/<pack>-facts/`:

| File | What's in it |
|---|---|
| `facts.jsonl` | One fact per line: thing, property, value, unit, scope, piece, source and `quality` (the passage's). |
| `conflicts.jsonl` | Facts whose thing, property and scope disagree. |
| `rejects.jsonl` | Every fact left out, with its passage and why. |

Lightwell (`crates/brain/src/lightwell.rs`) takes each `facts.jsonl` into `<library>/lightwell.db`. That file is SQLite, and
its `facts` table has `scope TEXT` and `quality REAL DEFAULT 1.0`; older databases get both columns on open. Bob keeps
one `pack.db` per pack; Lightsmith keeps one database for the whole library.

Installed plugins' knowledge files go in too: TACCO's ships and mining facts. Each "Property: value." sentence
becomes a row, the thing is the title without its maker, and the patch goes in the scope.

## 4. Looking facts up (`lightwell::lookup`, `lightwell::search`)

Exact thing hits come first. Then come links, 1 hop by default and 2 at most, and every hop must still match the
question. Word and meaning search over the packs follows. A line says "(sources disagree; check the others)" or
"(low confidence: read from text that may be damaged)" where that applies, so the model can say it isn't sure.
`LOW_QUALITY` is 0.7, as in Bob.

## 5. Not ported yet

- Bob's check against the printed pages (`goldenSample()`, `golden-pages.py`): a person marks about 30 facts per book
  true, false or can't tell. A pack is used in Bob only when every book passes at 90% and its A/B test passes.
  Lightsmith uses a pack once it is switched on in the Library.
- OCR for damaged pages, and Bob's PaddleOCR-VL formula reader.
