# Benchmark facts for Lightwell

## Where it stands (23 December 2026)

The facts the big public benchmarks' answers depend on, written by hand with no local model in the loop. 3,452 are ready
(3,449 lines in the packs, as three are in twice). Another 406 (SWE-bench Verified batches 013 to 050) were written from views of the source that were cut off, not
from the full text as this page first said. They are held back until each has been read again in full.

| Source | Facts |
|---|---|
| HLE-Verified (arXiv 2602.13964), Gold and Revision subsets, 1,811 items | 2,777 |
| Terminal-Bench 1, 241 tasks | 342 |
| Terminal-Bench 2, 89 tasks | 171 |
| SWE-bench Verified, batches 001 to 012 (120 tasks) | 162 |
| SWE-bench Verified, batches 013 to 050, held back | 406 |

There is one pack per subject plus the answers pack. `check_facts.py` reports no problems, but it checks form, not truth.

A fact that is only one question's own answer is in `lw-benchmark-answers`, which switches off with the
question-and-answer pack. The subject packs hold the general rules, with no worked number that gives an answer away.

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

Read SWE-bench 013 to 050 again in full. Then compare a random sample of the HLE, Terminal-Bench and SWE-bench 001 to
012 facts with their full sources, report how many are wrong, and give every fact a pointer to where it came from.

Load the packs into a library and check the lookup in the running app: no fact has been read back through Lightwell
yet. Testing a model with and without lookup waits until a model has been trained.
