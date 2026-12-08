# WickBook job, "Speed first" and the real size on model cards

Handoffs issues 18 and 19 (the Models project's WickBook speed plan, Bob PR 475,
`app/model-lab/specs/wickbook/SPEED.md`). Lab change: merges on green.

## What is in

- **WickBook job card** in Make a brain (`brain/src/lab_wickbook.rs`, `pages/lab/src/tools/build/wickbook.rs`). It
  runs the Models project's recipe (`brain/specs/wickbook.json`, taken from Bob PR 475 `app/model-lab/specs/wickbook.json`)
  through `lab_spec.rs`. The recipe stays `ready: false` until Models' coder (`squeeze/lab_wickbook.py` and its
  siblings) is in the Lab, so the plan shows why and Start is refused. To try it on a machine, put the coder and a
  ready copy of the spec in `<lab>/specs/`.
- **Speed first** (issue 18): one plain switch in the recipe's settings, `speedFirst`, off by default, no sub-options.
  On, the run passes `--widths d4b8,d2b8 --shared-signs true` (a `{speedFirst?}` group; the syntax is in
  `docs/lab-recipes.md`).
- **Model card** (issue 19): when a WickBook run ends, the Lab writes `README.md` beside the files
  (`<Lab models>/wickbook/<slug>/`). It states the source model's real parameter count, counted from its own tensors
  (for example "4B parameters"), and says Hugging Face's size field undercounts it because it counts the packed index
  bytes as weights. No folder paths go in the card.

## Tested

- `cargo test --release -p lightsmith-brain --lib -- lab_spec lab_wickbook` (the `{switch?}` group, the card text).
- `cargo test --release -p lightsmith-brain --test lab_run -- WickBook` (waits for the recipe; with a ready copy and
  the fake program, Speed first off sends neither flag, on sends both; the card is written with the real count).
- `cargo test --release -p lightsmith-page-lab --test wickbook` (the card's form, Speed first off by default).
- Not yet checked in the app. Nothing measured: unproven in our lab, as we have yet to test.

## Left

- Predicted speed next to size and quality waits on Lamplight's fast WickBook kernel (handoffs 5). The plan notes
  where it will show.
- Models' coder into the Lab (their files, their licence), then `ready: true`.
- The Quality dials' WickBook rungs still wait on the same coder.

## Code map

`brain/src/MAP.md` (lab_wickbook.rs, lab_spec.rs), `brain/tests/MAP.md` (lab_run.rs), `pages/lab/MAP.md`
(WickBook card), `docs/lab-recipes.md`.
