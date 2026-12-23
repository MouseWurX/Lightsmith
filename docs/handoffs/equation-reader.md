# Handoff: equations a PDF only draws, read by two models

The owner's ask (23 Dec 2026): "get it working", about the check suggested after comparing Docling, GLM-OCR and
PaddleOCR-VL on 20 hard maths pages. Each small model wrote about 15 of 332 items that read fine and were wrong, so
neither may be trusted alone.

## Code map locations

All in `crates/brain/src/` ([MAP.md](../../crates/brain/src/MAP.md)):

- `pdf_layout.rs`: `pdf_text_with(bytes, ask)` hands over each equation it would mark unreadable, as a `Spot` (page,
  area, the letters stored there), and puts the answer in place of the mark. `pdf_text` asks nobody.
- `equation_reader.rs`: cuts the equation from a picture of its page and decides (`settle`). No model code here.
- `latex.rs`: takes a model's LaTeX apart, so two spellings of one equation compare equal, and writes it one way.
- `equation_reader_run.rs`: runs it in the app (`during`, `on_card`), through `engine/reader.rs`.
- `examples/read_equations.rs`: reads one PDF with a brain's own settings, for checking by hand.

## How it works

1. While a pack is built from PDFs, or a dropped PDF is digested, marked equations with something stored behind them
   are cut out at 200 dots an inch. Other text in the cut is painted white.
2. GLM-OCR reads them all. A reading whose signs or whole numbers differ from the stored ones is dropped.
3. PaddleOCR-VL reads what is left. An equation is kept only when both readings are the same, places included.
4. Everything else keeps the mark `[equation not readable in this PDF]`, and no fact may use it.

It refuses, without asking a model: an equation drawn as shapes with nothing stored; one with other text among its own
signs; one whose ink runs off the cut; and, after reading, one with a bracket left open. These would be half equations.

The models run on the graphics card when there is room, otherwise on the processor, one at a time. Answers are kept in
`<library>/equations-read.jsonl`, so a second build doesn't read them again. There is no switch: it is on when both
models are downloaded. `library_get::READER` is 4, so packs built before show as due a rebuild.

## How it was checked

RESULTS_HERE

## Where it stands, and the next step

- Not yet checked in the app, and not run on a graphics card: speed and memory there are unproven in our lab, as we have
  yet to test.
- A book's marks with nothing stored (older fonts, equations drawn as outlines) can't be checked, so they stay marked.
- The next step is one maths book built as a pack in the app, with both models downloaded.

## What failed

- Comparing the models' text as written: they spell the same equation many ways. `latex.rs` exists for this.
- Comparing only the digits: it let through a changed sign and a digit turned into a power.
- Trusting the PDF reader's letters. The check showed it dropping some: a string written as hex lost each letter its
  font's map leaves out ("-2ρ" stored as "-ρ"), and fonts with codes of their own printed wrong letters. Both are fixed
  in `doc_text.rs` (`decode_marked`).
- Cutting out each mark by itself: a matrix came as several cuts, and half a matrix could pass both checks.

Credits: GLM-OCR (Z.ai, MIT), PaddleOCR-VL 1.6 (PaddlePaddle, Apache-2.0), hayro (MIT or Apache-2.0).
