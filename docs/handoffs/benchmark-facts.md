# Benchmark and textbook facts for Lightwell

## Where it stands (23 December 2026)

The facts the big public benchmarks' answers depend on, written by hand with no local model in the loop: 3,858 in all.
SWE-bench Verified batches 013 to 050 were first written from views of the source that were cut off. All 406 of those
facts have since been read again against the full task and the full patch: 53 were wrong or missing a condition and
were rewritten, and 80 version labels were corrected.

A random sample of the rest was then compared with the full sources:

| Set | Sampled | Result |
|---|---|---|
| SWE-bench Verified 001 to 012 | 20 | none wrong; 34 astropy version labels in the set were replaced by the fixing pull request |
| HLE-Verified | 60 | 5 wrong or missing a condition, 4 more that cannot be understood on their own |
| Terminal-Bench 1 and 2 | first 18 of 32 | about 7 wrong or missing a condition |

A second look at 263 HLE facts (batches 001 to 006, then 90 at random) found none wrong and two missing a condition, now
added. It mostly used the best-matching source sentences rather than the whole item, so it is a weaker check than the
sample above. Terminal-Bench has not been reread.

So all the Terminal-Bench and HLE facts are out of the loadable packs until they have been read again. Sixteen of
the faults found in the samples are corrected; HLE 047 line 28 is not. The packs hold SWE-bench Verified and the nineteen books and sources below: 2,661 facts.

| Source | Facts |
|---|---|
| HLE-Verified (arXiv 2602.13964), Gold and Revision subsets, 1,811 items | 2,777 |
| Terminal-Bench 1, 241 tasks | 342 |
| Terminal-Bench 2, 89 tasks | 171 |
| SWE-bench Verified, 500 tasks | 568 |

There is one pack per subject plus the answers pack. `check_facts.py` reports no problems, but it checks form, not truth.

A fact that is only one question's own answer is in `lw-benchmark-answers`, which switches off with the
question-and-answer pack. The subject packs hold the general rules, with no worked number that gives an answer away.

## Textbooks

| Book | Licence | Facts | Reread against the source | Wrong |
|---|---|---|---|---|
| OpenStax, Prealgebra 2e | CC BY 4.0 | 399 | 70 | 0 |
| OpenStax, Intermediate Algebra 2e | CC BY 4.0 | 320 | 40 | 0 |
| OpenStax, Algebra and Trigonometry 2e | CC BY 4.0 | 328 | 42 | 0 |
| Levin, Discrete Mathematics, 3rd edition | CC BY-SA 4.0 | 174 | 40 | 0 |
| Chase, Technical Mathematics | CC BY-NC-SA 4.0, so in a pack of its own | 51 | 17 | 0 |
| Kueker, Notes on Mathematical Logic | none stated | 69 | 20 | 0 |
| Aslanyan, Number Theory lecture notes | none stated | 61 | 20 | 0 |
| Hefferon, Linear Algebra | free; licence not in the PDF | 108 | 18 | 0 |
| Borovik and Gardiner, The Essence of Mathematics | CC BY 4.0 | 44 | 10 | 0 |
| Judson, Abstract Algebra | GFDL 1.2 | 102 | 18 | 0 |
| Lafferriere and others, Introduction to Mathematical Analysis I | CC BY-NC 4.0, so in a pack of its own | 49 | not yet | |
| Surowski, Advanced High-School Mathematics | none stated | 96 | not yet | |
| Raji, Elementary Number Theory | none stated | 40 | not yet | |
| Chandra and others, Notes on Mathematics | none stated | 42 | not yet | |
| van den Dries, Mathematical Logic | none stated | 55 | not yet | |
| Keef and Guichard, Introduction to Higher Mathematics | none stated | 53 | not yet | |
| Beezer, A First Course in Linear Algebra | GFDL | 46 | not yet | |
| Hutchinson, contemporary mathematics (chaos, fractals, topology) | none stated | 45 | not yet | |
| Mental maths tricks (web article, 2007) | none stated | 11 | not yet | |

The books from Chase down were checked without a publisher's source, so their quotes are compared with the PDF's own text. Chase's PDF draws its
numbers as pictures: only the words are compared by script, and the numbers were read from the page.

The rereading was done by the same reader that wrote the facts, so it is not an independent check.

How each fact is made: it is written beside the exact words of the book it rests on. A script refuses it when those words
are not in the publisher's source, when a number in it is not in those words (unless the line is marked as going beyond
the book), when it runs over Lightwell's length limit, or when it repeats an earlier book's fact. The quotes are then
compared with the text of the PDF edition the reader owns. Mistakes in the books are corrected, noted at the top of each
chapter's file, and never copied.

## Lookup, asked with the books loaded

- One and two digit numbers in a question no longer choose its facts ("the line through (2,3) and (7,6)" had fetched
  lists of factors).
- A question written in symbols is also looked up in words: "2/3 + 1/4" as adding fractions, "x^5" as powers, "3 + 2i"
  as complex numbers, "|x| < 3" as an absolute value inequality.
- `y'' + 4y = 0` and `dy/dx = xy` are looked up as differential equations, `f'(x)` as a derivative.
- `∩`, `∪`, `∘`, `det(`, `A^T` and a series such as `1^3 + 2^3 + ... + n^3` are looked up by their names.
- Facts are named for what is done, questions ask to do it: "divide" also looks for "dividing".
- A word few of the found facts share counts for more, and a fact whose whole name is in the question comes first.
- The first question after a pack is added finds its facts. Before, the pack was indexed only after that search.
- A newer pack unpacked over an old one is indexed again. Before, search went on finding the old facts.

Each set of questions was written before its first run. Counted by hand: whether a fact that answers the question, or
gives the rule for it, is among the 8 lines Lightwell hands over.

| Questions | First run | After the fixes it led to |
|---|---|---|
| Set 2 | 20 of 30 | set used for fixing, not counted again |
| Set 3 | 22 of 30 | the same |
| Set 4, harder wording | 14 of 30 | 25 of 30 |
| Set 5 | 22 of 30 | 23 of 30 |
| Set 7, linear algebra | 16 of 20 | |
| Set 8, geometry | 11 of 12 | |
| Set 9, abstract algebra | 11 of 15 | |
| Set 10, calculus and statistics | 20 of 30 | set used for fixing |
| Set 11, the same subjects | 17 of 25 | |
| Set 12, equations and number theory | 16 of 20 | set used for fixing |
| Set 13, calculus | 11 of 16 | |
| Set 14, logic | 14 of 15 | |
| Set 15, sets, number theory, linear algebra | about 17 of 24 | about 23 of 24 |
| Set 16, chaos, topology, mental arithmetic | about 15 of 20 | |

So expect about two in three on a new question. One reader wrote the questions, fixed the lookup and counted, so this is
not an independent score. Known misses: everyday wording that shares no word with the fact ("how many committees", "put
on a shelf"), `a^7 / a^3`, the domain of `sqrt(x - 5)`, and the vertical asymptote of `1/(x-4)`, where facts named "Graph
of f(x)" fill the lines. No book here teaches calculus from the start, so the
derivatives and integrals of common functions have no facts. Search by meaning has not been tried on these sets.
Some of the wording added to facts after sets 2 to 4 came from their misses.

## What was corrected

280 facts were wrong and were rewritten, 328 were too vague and were sharpened, and 30 were dropped because the source
did not support them. 163 of the benchmarks' own answers are wrong; each is listed with our value and how it was
checked. 162 of those are HLE items: 123 of their answers came from HLE-Verified's own automated repair, 39 are
original answers that the verification left alone, 9 of them in the Gold subset it calls fully validated. Lightwell
holds the corrected value, so a model reading these facts can be marked wrong on those items.

## Where the pieces are

- Code map: [crates/brain/tools/bench-facts/MAP.md](../../crates/brain/tools/bench-facts/MAP.md).
- The facts, the per-batch record and the list of wrong benchmark answers are data, kept with the project's files, not
  in this repository.
- Importing a pack folder into a library is `facts_import.rs`, added by the outside knowledge bases work.

## Next step

Read the Terminal-Bench facts again, then the HLE facts outside maths and physics, and correct the faults the sample
found.

Then the rest of the textbooks: proofs, logic and arithmetic.

Load the packs into a library and check the lookup in the running app; it has been tried only from a test. Testing a
model with and without lookup waits until a model has been trained.
