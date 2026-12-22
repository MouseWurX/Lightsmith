# Handoff: the Lab's write, mistakes, build, teach and Hugging Face look-up routes in the Rust brain

Ports Bob's lesson writer, lesson builder, teaching on this machine and the Forge's Hugging Face look-up (Bob 4ac3ae6:
lab-write.js, lab-skills.js, lab-build.js, lab-build-sample.js, lab-teach.js, lab-teach-script.js, lab-hf.js) to the
Rust brain, so these Lab routes no longer need Node.

## Code map locations

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `lab_write.rs` (POST /api/lab/write, /mistakes), `lab_build.rs`
  (/build, /build/sample), `lab_teach.rs` (/teach/plan, /start, /rented, /use, /trainer, /trainer/remove),
  `lab_hf.rs` `forge_hf` (/forge/hf), `lab_plans.rs` `plan_write` and `plan_build` (the plans these jobs share with
  /write/plan and /build/plan), `lab_survey.rs` (an exchange now carries its thumbs-up and where it came from).
- `crates/brain/data/lab/teach.py`, `fetch.py`: the trainer scripts, taken word for word from lab-teach-script.js.
- [crates/brain/tests/MAP.md](../../crates/brain/tests/MAP.md): `lab_run.rs` tests `a_lesson_set_written_by_a_teacher`,
  `lessons_from_my_mistakes`, `lessons_built_from_my_files`, `a_brain_taught_here`, `teach_plans_and_the_trainer_pack`.
- [crates/brain/PORT.md](../../crates/brain/PORT.md): row "lab-jobs: write, build, teach".

## Where it stands

Ported and tested with fake engines: a fake teacher server (answers picked by words in the request), a fake trainer
(`python`, `llama-export-lora`, `llama-quantize` stand-ins) and a fake Hugging Face hub. Nothing is rented and nothing
is uploaded in tests. Routes are in the `lab-jobs` group (and `forge` for /forge/hf), so they follow that group's
cut-over switch.

Deliberate differences from Bob:

- Bob writes lessons by running a throwaway Bob. Lightsmith runs each lesson through its own front desk on a stand-in
  home in a temp folder (removed when done), so the lessons carry Lightsmith's wording and tools.
- /forge/hf is only the look-up, as in Node. Nothing here uploads to Hugging Face; uploads stay in the Forge's rented
  runs behind the standard quant-name guard (PR 146).

Not yet checked in the app. Real teaching on a graphics card, the trainer pack download (uv, Python, libraries) and
real teacher brains are unproven in our lab, as we have yet to test.

## Next step

- A person runs Write lessons, Build lessons and Teach in the app on a real machine.
- Best answers (/best/*) builds on `lab_teach.rs` (`fetch_base`, `fold_full`, `write_scripts`, `trainer_state`,
  `quiz_file` are `pub(crate)` for it); `lab_view.rs` still has its own copy of the trainer state for GET /api/lab/teach.

## What failed

Nothing so far.
