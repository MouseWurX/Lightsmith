# Benchmark facts for Lightwell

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

So the Terminal-Bench facts must not be loaded until all 513 have been read again, and the HLE facts outside maths and
physics need the same. The faults found in the sample are not corrected yet.

| Source | Facts |
|---|---|
| HLE-Verified (arXiv 2602.13964), Gold and Revision subsets, 1,811 items | 2,777 |
| Terminal-Bench 1, 241 tasks | 342 |
| Terminal-Bench 2, 89 tasks | 171 |
| SWE-bench Verified, 500 tasks | 568 |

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

Read the Terminal-Bench facts again, then the HLE facts outside maths and physics, and correct the faults the sample
found.

Load the packs into a library and check the lookup in the running app: no fact has been read back through Lightwell
yet. Testing a model with and without lookup waits until a model has been trained.
