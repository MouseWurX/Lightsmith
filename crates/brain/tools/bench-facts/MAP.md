# crates/brain/tools/bench-facts

Job: turn the benchmark facts written for Lightwell into loadable packs, and check them against Lightwell's import
limits before they are loaded.

| File | What it does |
|---|---|
| `write_facts.py` | Writes one batch of facts as `<facts root>/<benchmark>/facts/NNN.jsonl` and records the batch in `RECHECK.md`. Takes the facts root as an argument or in `BENCH_FACTS_DIR`. |
| `check_facts.py` | Reads every `<facts root>/*/facts/*.jsonl` and reports facts over 900 characters, values over 180, a fact that only repeats a question's own answer outside the answers pack, and two rows that share a thing, property and scope. Prints `problems: N`. |
| `build_packs.py` | Builds one pack folder per subject (`facts.jsonl` plus `pack.json`) from the checked facts. Takes the facts root and the output folder. |

The facts themselves are not in this repository: they are data, kept with the project's files.
A fact that is only one question's own answer goes in the pack `lw-benchmark-answers`, which switches off with the
question-and-answer pack; the general rules stay in the subject packs.
