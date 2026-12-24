# Handoff: Lightwell keeps equations and facts whole

The owner's ask (22 Dec 2026): earlier page splitting "broke equations" and "fucked up the facts"; get it figured out,
and fix what else is wrong with Lightwell. An audit of the old code found ten faults, all handled here.

## Code map locations

All in `crates/brain/src/` ([MAP.md](../../crates/brain/src/MAP.md)): `page_html.rs`, `mathml.rs`, `page_pieces.rs`,
`pdf_layout.rs`, `agent/doc_text.rs` (`pdf_drawn`), `fact_keys.rs`, and changes in `library_get.rs`, `library_facts.rs`,
`lightwell_sort.rs`, `lightwell.rs`, `library.rs`, `knowledge.rs`, `passage_quality.rs`, `facts_fidelity.rs`. One line on the
Library page (`crates/ui/src/panels.rs`).

## What was wrong, and what it does now

1. **Web pages lost powers, fractions and matrices.** Pages now give LaTeX: the page's own where it carries it
   (annotation, alttext, MathJax script, image alt), else written from MathML. Tables keep columns, code its lines.
2. **Cuts went through equations, tables, proofs and code.** A piece aims at 1,100 characters and may grow to 2,400 to
   keep one whole. A longer table repeats its header; an equation stays with the sentence before and its "where".
3. **PDFs lost powers and could crash.** The app's own reader places every letter, so powers, indexes, tables and headings
   come back. Fractions, roots, sums and matrices drawn in a PDF can't be rebuilt safely: the text says
   `[equation not readable in this PDF]` there, and no fact may use it. `pdf-extract` is gone (it panicked on 35 of 180
   damaged files); `lopdf` stays only to open PDFs locked with an empty password.
4. **A brain's LaTeX was eaten by JSON** (`\frac` became "rac", `\alpha` lost the fact): `fact_keys::json_line`.
5. **The fact check ignored signs and operators.** 10^3 for 10^-3, F = m/a for F = ma, C++ for C and MW for mW are now left
   out and logged in rejects.jsonl. A formula must be in the passage whole; only its spelling may differ.
6. **Sort merged different facts** (MW and mW, C and C++, p > 1 and p < 1, "1, 2" and 12): `name_key`, `value_key`.
7. **A 200-passage trial replaced a pack's whole facts.** It has its own pack, `<id>-trial-facts`, removed by the next
   whole run.
8. **Old progress brought back old facts** after a pack was built again: each line now carries a mark of its text.
9. **Code comments became headings, and an article was cut at "Notes" or "Sources of ..."**: only closing lists go.
10. **Lookup**: plurals match, a fact in two packs takes one line with both sources, two packs that disagree are flagged,
    "what is X" leads with its definition, a list in one passage is not a
    disagreement, m⁻³ is not damage, facts from a benchmark pack say so and switch off
    with it.
11. **Tables** (24 Dec 2026, suggested by the Models project): a short cell is said in each column and row it spans, one
    over 200 characters or holding a table once. One page's text has a limit (`page_html::WRITTEN`, `TIMES`), far above
    what real pages need.

## Packs made before this need building again

`pack.json` carries `reader` (`library_get::READER`, now 3 since the PDF maths work, [pdf-maths.md](pdf-maths.md)). The Library page marks packs from pages that lack it, and
facts read from them. Get the pack, or add its folder, again, then pull its facts out again. Digest does so by itself.

## Where it stands

- Tests with fakes for every item. Real pages read on 23 Dec 2026: three Wikipedia articles (347 of 348 equations matched
  their source in some piece; the other differs only in a style command), an arXiv paper as HTML (693 of 693), two SciPy
  pages and three SciPy and SymPy manuals, a Python manual page and an MIT course page. PDFs: "Attention Is All You
  Need" and three other papers, locked copies, and 240 damaged copies without a crash.
- Not yet checked in the app. Not tried on a real Kiwix ZIM or OpenStax book. No brain has read passages with the new
  rules yet, so how many good facts the stricter check leaves out is unproven in our lab, as we have yet to test: look
  at rejects.jsonl after the first run.
- Joined with the outside knowledge bases (PR 182), which carries this work into main. The `reader` line is written in
  `build_keeping`, and `both_numbers` wraps the filtered query in `search`.

## Next step

Build one subject pack again, run the 200-passage trial, and read its facts beside rejects.jsonl.

## Known limits

- PDF fractions and roots are read since [pdf-maths.md](pdf-maths.md); sums with limits and matrices are still marked. Use the LaTeX or HTML version of a paper where there is one.
- The same quantity in two units (100 C and 212 F) still shows as a disagreement.
