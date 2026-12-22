# Handoff: heal after a cut, and WickTrim, in Make a brain

Lab gap list items 5 and 6 (Models project, 7 December; Bob repo `app/model-lab/tutorials/gaps.md`). Split agreed
with the owner: Lightsmith builds the screens and jobs, the Models project sends the recipes ("spec from Models").

## Where it stands

- Done in code: both jobs, their forms, the recipe plug-in point, tests. The full verify command passes on Linux.
- Both recipes are not in yet. `crates/brain/specs/heal.json` and `wicktrim.json` say `"ready": false`, so the forms show
  "Waiting for the recipe" and Start is refused with the reason.
- Not yet checked in the app. Nothing has run on a real model or a real card; no gain is claimed.
- Changes to the Lab need the owner's review.

## What it does

- **Heal this model**: a button on every finished build job in Make a brain. It opens a form under the job: lesson
  set (never-train sets refused), the recipe's settings (today: neutral text share, 25%), the name. Start runs the
  Models program on the job's file toward the parent model's odds, then the Lab test on the healed file. The heal run
  shows in Build jobs with the program's summary and table and the Lab test beside the cut model's; Use this model
  works on it.
- **WickTrim**: a new job card. Its own form: a full-size model, a size budget (starts at half), drift measured
  against BF16/F16 or a Q8_0, allow expert cuts (MoE only), a lesson set to measure on. Start runs the Models program;
  the run shows its summary, table and the WQH files it wrote.
- **The plug-in point** (`crates/brain/src/lab_spec.rs`, contract in `docs/lab-recipes.md`): a recipe is a spec JSON naming
  the program, arguments with `{fields}`, form settings and wording. A spec in `<lab>/specs/` overrides the built-in
  one, so Models can try a recipe on a machine before it ships.

## Next steps

1. When Models sends the heal recipe: fill `crates/brain/specs/heal.json` (program, args, settings, `ready: true`), ship
   the program if it is a script, and run a heal on the desktop (GPU lock rule applies).
2. Same for WickTrim. Open question for Models: do WQH files load in Lamplight, and should the job run the Lab test on
   them? Today it does not.
3. Once the lesson filter (branch `claude/project-thread-lwxfna`, `lab_filter.rs`) is on main: call
   `train_problems` in `lab_heal::plan` and offer passed-only lessons.
4. Done (PR 70 merged): the heal measures drift (Surprise, KLD, same top word) of the squeezed file and of the
   healed file against the parent's saved odds, when the parent is BF16, F16, F32 or Q8_0 and llama-perplexity is
   there. The job card shows both lines.
5. The job cards overflow at 1280 px (gap item 13, the release thread): WickTrim is the seventh card and sits in the
   third column, which is cut off until that fix lands.

## Code map

- `crates/brain/src/MAP.md`: `lab_spec.rs`, `lab_heal.rs`, `lab_wicktrim.rs`; routes in `lib.rs` ROUTES.
- `crates/brain/specs/`: the built-in recipe specs.
- `crates/pages/lab/MAP.md`: `src/tools/build/heal.rs`, `wicktrim.rs`, `spec_form.rs`; hooks in `build.rs` and `recipe.rs`.
- Tests: `crates/brain/tests/lab_run.rs` (three heal and WickTrim cases, fake `lab-recipe` program), `crates/brain/src/lab_spec.rs`
  unit tests, `crates/pages/lab/tests/heal_wicktrim.rs`.
