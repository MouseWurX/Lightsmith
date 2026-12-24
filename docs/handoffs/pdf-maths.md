# Handoff: maths in PDFs reaches Lightwell whole, or is marked

The owner's ask (23 December 2026): digest the maths PDFs without destroying facts. The rule behind every choice here:
what can't be read for certain is marked, never guessed and never dropped in silence.

## Code map locations

In `crates/brain/src/` ([MAP.md](../../crates/brain/src/MAP.md)):

- `agent/doc_text.rs` `pdf_drawn`: letters, lines and pictures of each page, with their places. New: drawn letters
  (`Outline`, table `data/pdf-outlines.tsv`), pieces of page kept apart (`written_out`), a font's own code list
  (`code_list`), Adobe's two-byte fonts with an empty map (`adobe_order`), `LOST` for a letter nobody names.
- `agent/pdf_glyphs.rs`, `data/pdf-glyphs.json`: glyph names of the maths fonts, accents and the missing equals sign.
- `pdf_layout.rs`: `build` puts back fractions, roots, accents and lines over letters; `lines` places powers and indexes;
  `flattened` marks powers that a PDF prints on the line; `find_built` marks what is left.
- `page_pieces.rs`: a heading right under another is kept.
- `examples/read_pdf.rs`: prints a PDF's pieces, to compare with the page.

`library_get::READER` is 3, so packs made from PDFs before this say they need building again.

## What was wrong

- OpenStax draws its equations as shapes: numbers vanished with no mark at all.
- An equals sign with an unusual name vanished about 2,000 times in one book.
- Formulas in larger print were taken for headings, and a heading with nothing under it was dropped.
- A table's head row over its first row was read as a fraction (truth tables, group tables).
- One book (Redden, Elementary Algebra) prints x cubed as "x3" on the line, and nine halves as "92". The PDF itself has
  lost them. They are now marked; that book needs another edition.

## How it was checked

45 maths, arithmetic and logic books (about 12,000 pages), read whole without a crash.

1. **Against the publishers' own files.** Every one-line formula in the source, looked for in the text of the PDF:

   | Book | Formulas | Whole | Letters right, layout differs | Not found |
   |---|---|---|---|---|
   | Prealgebra 2e | 9,236 | 9,099 | 8 | 129 |
   | Intermediate Algebra 2e | 12,163 | 11,582 | 69 | 512 |
   | Algebra and Trigonometry 2e | 12,168 | 11,113 | 62 | 993 |
   | Abstract Algebra (Judson) | 3,558 | 3,136 | 15 | 407 |

   "Not found" is mostly formulas in pictures or marked as unreadable, and differences between the editions. Formulas on
   several lines (matrices, aligned steps) are not in this count.
2. **Every letter accounted for.** Letters and digits drawn on each page against those in its pieces. On pages with no
   mark, about 1,200 of roughly 15 million are missing. The ones looked at were titles printed twice for a shadow, and
   footnote numbers.
3. **By eye**, sample pages of nine books beside their text. That is where the headings, tables and flattened powers above were found.

## What is still marked, not read

Matrices, sums and products with limits, systems of equations with a brace, large brackets of some fonts, formulas that are
pictures. About 38,800 marks are left in the 45 books, from 46,900 when most losses had no mark. Worst: Brin, Redden,
Intermediate Algebra 2e, Beezer, Sen and Powers, Stitz and Zeager.

## Where it stands

Not checked in the app. No facts have been made from any of these books yet. Drawn letters are known only for the
OpenStax fonts tried here; others are marked.

## Next step

Make the facts from the publishers' own files where there are any (OpenStax, Judson, Beezer), after checking the
edition, and from the PDF only elsewhere. Books have mistakes too: Prealgebra 2e's chapter 4 review prints
a/c + b/c = (a+c)/c, so a formula is checked for being true as well as for matching the page.
