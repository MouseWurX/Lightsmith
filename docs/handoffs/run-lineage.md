# Handoff: Lab run comparison with lineage, and the lesson ledger

Models project gap list item 11 (Bob repo `app/model-lab/tutorials/gaps.md`, items 10 and 18 there).
Branch `claude/project-thread-px8l8q`.

## What it does

- **GET /api/lab/lineage** (`crates/brain/src/lab_lineage.rs`, group `lab`, reads files only, Lightsmith only: no Node route).
  - `runs.<id>`: for each step run in `<lab>/runs/*/run.json`: `parent` (an input of kind brain/model/gguf/base/parent,
    else the settings brain/model/base/from), `lessons` (each lesson set with the hash recorded when the run started,
    `changed` when the set's hash now differs, `gone`, `neverTrain`), `method` (step, name, protocol stage, role
    training/healing/none, `how` from settings method/kind/how, pipeline), `cost` (the run's own `cost` when it has
    dollars, `{free:true}` for a here-only step), `madeFrom` (the runs that made its inputs, from `<lab>/index.json`,
    up to 6 generations).
  - `sets`: the lesson ledger, one row per lesson set: hash now (`lab_steps::content_id`, the same id runs record),
    deterministic `split` {training, healing}, `scored`/`passed`/`failed`/`unscored` from `<set>/filter.json`
    (written by the lesson filter thread's `crates/brain/src/lab_filter.rs`), `neverTrain` (the `NEVER-TRAIN` file), and
    `runs` {training, healing, other} that used the set.
  - `splitRule`: the split rule in words, shown on the page.
  - No file paths leave the route; models and sets are named by file or folder name.
- **Lab page, Steps and pipelines** (`crates/pages/lab/src/tools/steps.rs`): Compare gets Method, Parent model, Lesson sets,
  Made from rows right after Step, and a better Cost cell; a new Lesson ledger table under Runs. A brain without the
  route shows the page as before, with no error.

## Agreed with other threads

- Lesson filter thread (branch `claude/project-thread-lwxfna`): `<set>/filter.json` =
  `{passed, failed, unscored, total, at, rulesReady}`; `NEVER-TRAIN` is the never-train mark; that thread leaves
  `filter.json` out of `content_id` so scoring a set doesn't change its hash. Until it merges, a scored set shows
  as "changed since" on runs that used it.

## Open

- **The split rule is a stand-in.** gaps.md says "our deterministic split (training third, heal two-thirds)" but not
  how lessons are assigned. Lightsmith uses SHA-256 of the trimmed line, first 8 bytes mod 3 == 0 is training
  (`lab_lineage::is_training`). Needs the Models project's exact rule; change that one function when it arrives.
- Make-a-brain runs (`<lab>/runs.json`, quants and cuts) are not in this comparison; they already record `from`
  (parent) and `recipe`. Step runs only.
- Costs show only what a run record holds; Forge runs write their cost when they end (Node's forgeLive, not ported).
- Not yet checked in the running app; picture test pages/lab/tests/lineage_shot.rs. Merged on green per the owner's Dec 7 rule.

## Tests

- `cargo test --release -p lightsmith-brain --test lab_lineage` and `--lib lab_lineage`
- `cargo test --release -p lightsmith-page-lab --test learn steps_`

## Code map

`crates/brain/src/MAP.md` (lab_lineage.rs row), `crates/pages/lab/MAP.md` (steps.rs row).
