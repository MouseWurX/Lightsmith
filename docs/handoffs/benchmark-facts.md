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

So all the Terminal-Bench and HLE facts are out of the loadable packs until they have been read again. The faults found
in the sample are not corrected yet. The packs hold SWE-bench Verified and the seven books below: 1,970 facts.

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
| Chase, Technical Mathematics | CC BY-NC-SA 4.0, so in a pack of its own | 51 | not yet | |
| Kueker, Notes on Mathematical Logic | none stated | 69 | not yet | |
| Aslanyan, Number Theory lecture notes | none stated | 61 | not yet | |

The last three have no publisher's source, so their quotes are compared with the PDF's own text. Chase's PDF draws its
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
- Facts are named for what is done, questions ask to do it: "divide" also looks for "dividing".
- A word few of the found facts share counts for more, and a fact whose whole name is in the question comes first.
- The first question after a pack is added finds its facts. Before, the pack was indexed only after that search.
- A newer pack unpacked over an old one is indexed again. Before, search went on finding the old facts.

Each set of 30 questions was written before its first run. Counted by hand: whether a fact that answers the question, or
gives the rule for it, is among the 8 lines Lightwell hands over.

| Questions | First run | After the fixes it led to |
|---|---|---|
| Set 2 | 20 of 30 | set used for fixing, not counted again |
| Set 3 | 22 of 30 | the same |
| Set 4, harder wording | 14 of 30 | 25 of 30 |
| Set 5 | 22 of 30 | 23 of 30 |

So expect about two in three on a new question. One reader wrote the questions, fixed the lookup and counted, so this is
not an independent score. Known misses: everyday wording that shares no word with the fact ("how many committees", "put
on a shelf"), `a^7 / a^3`, the domain of `sqrt(x - 5)`, and the vertical asymptote of `1/(x-4)`, where facts named "Graph
of f(x)" fill the lines. The area of a parallelogram has no fact yet. Search by meaning has not been tried on these sets.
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

Then the rest of the textbooks, arithmetic and logic first.

Load the packs into a library and check the lookup in the running app; it has been tried only from a test. Testing a
model with and without lookup waits until a model has been trained.
