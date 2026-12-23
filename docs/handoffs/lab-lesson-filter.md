# Handoff: Lab lesson filter and guards

Branch `claude/project-thread-lwxfna`. Lab gap list items 1 and 2 of the Models project's list (Bob repo,
`app/model-lab/tutorials/gaps.md`, its items 7, 8 and 9). Lightsmith builds the screens and jobs; the scoring rules and
the held-out matching rule come from the Models project ("spec from Models") and plug in where marked below.

## Code map locations

- `crates/brain/src/lab_filter.rs` (row in `crates/brain/src/MAP.md`): the checks (`CHECKS`), scoring, hand review files, guards,
  and the three routes (group `lab-filter`, in `crates/brain/src/lib.rs` `ROUTES`, row in `crates/brain/PORT.md`).
- Guard hooks: `crates/brain/src/forge.rs` `forge_plan`, `crates/brain/src/lab_plans.rs` `lab_plan`, `crates/brain/src/lab_steps.rs`
  `protocol_plan` (Pairs refuses a guarded set; Clean reads the set's own hand review first).
- `crates/brain/src/lab_steps.rs` `content_id`: leaves `filter.json` out, beside `NEVER-TRAIN`.
- `crates/pages/lab/src/tools/filter.rs` (row in `crates/pages/lab/MAP.md`, new): the Dataset filter page.
- Tests: `crates/brain/tests/lab_filter.rs`, unit tests in `lab_filter.rs`, `crates/pages/lab/tests/filter.rs`.

## Files on disk

| File | Written by | Read by |
|---|---|---|
| `<set folder>/NEVER-TRAIN` (text: the reason) | Dataset filter's switch; Steps for study-only outputs | every guard; lineage and heal threads |
| `<set folder>/filter.json` `{passed, failed, unscored, total, at, rulesReady}` | each scoring of the set | run lineage ledger (gap item 11) |
| `<lab>/lesson-reviews/<set id>.json` `{set, marks: {idea: {mark, why, at}}}` | hand review | the filter |
| `<lab>/lesson-reviews/<set id>.clean.json` `{wrong: [{folder, idea, why}]}` | hand review (only while a lesson is marked wrong) | Clean (`--review`) |
| `<lab>/guards/held-out.jsonl` (one job per line: `messages`, or `prompt`/`ask`) | whoever imports the 65 held-out jobs (not written yet) | the guard here; the held-out test in Benchmarks (other thread) |

## Where Models' rules plug in

- "Job done well" and "Right answer": `CHECKS` in `lab_filter.rs`. Today each answers "not scored"; set `ready: true`
  and give its `judge` function when the rule arrives. A lesson passes only when every check passes, or when a person
  marks it right and no check fails it.
- "Clean tool calls" uses Clean's existing rule (a call to a tool its own tool list doesn't offer fails).
- Held-out matching: `ask_key` (Clean's prompt norm) is a placeholder rule.

## Where it stands (7 Dec 2026)

- Built and tested: `cargo build --release --locked --workspace && cargo test --release --locked --workspace` passes on
  Linux (71 test suites). Not yet checked in the app. No screenshot: the Lab page tests have no picture harness yet.
- Merges on green under the owner's rule of 7 Dec (Lab changes that work don't wait on his review).
- The routes are off by default (group `lab-filter`); switch on with `--rust lab-filter` (or `all`).

## Next steps

1. Plug in Models' rules for the two waiting checks and the held-out match.
2. Import the 65 held-out Bob jobs into `<lab>/guards/held-out.jsonl` (with the Benchmarks held-out test thread).
3. Not done here, from the same gap item: a warning when a Hugging Face set is added without a date or source; the
   deterministic training/heal split and passed counts (gap item 10, the lineage thread shows some of this).
4. A person uses Dataset filter in the running app.

## What failed or was left

- Nothing failing. Scoring reads the whole set on every page turn; fine for thousands of lessons, slow for very large
  sets (unproven in our lab, as we have yet to test).
