# Handoff: Lab quality checks and the held-out test

Gap list items 3, 16 and 17 from the Models project (Bob repo `app/model-lab/tutorials/gaps.md`): KLD and "same top
word" beside Surprise on the ladder and on made models; the 65 held-out Bob jobs as one 3-round test with the swing
shown; the quality bar applied for you. Branch `claude/project-thread-nr69wn`.

## Where it stands

Built and tested with fake engine programs. Not yet checked in the app, and nothing has run on a real model.

- **Drift** (`crates/brain/src/lab_quality.rs`): the reference file runs once with `llama-perplexity --kl-divergence-base`
  (its next-token odds saved to `reference-odds.kld`), then each made file runs with `--kl-divergence` and gives
  Surprise, mean KLD and "same top p". The odds file is deleted when the job ends, however it ends. An engine that
  can't save odds falls back to Surprise alone.
- **Ladder**: a new step "Save the full-size model's next-word odds" after the importance matrix. Each size gets
  `kld` and `sameTop`; the table adds "KLD vs BF16/F16", "Same top token", "PPL vs level above" and "Quality bar",
  with a line naming the sizes that need a jobs check and where the bar first fails. Older ladders show as before.
- **Make a brain**: a last step "Measure drift from <parent> (<type>)" when a cut or a running file made a new file
  and the parent is BF16, F16, F32 or Q8_0. The report's `drift` shows in the run card and in My Lab.
- **Quality bar**: `lab_quality::BAR` (pass at most 3% worse Surprise than the level above; 3-5% needs a jobs check
  and is never the default; over 5% fails). The first ladder size is judged against the full-size file.
- **Held-out jobs**: read from `<lab>/guards/held-out.jsonl`, the same file the lesson guard (gap item 2, branch
  `claude/project-thread-lwxfna`, `crates/brain/src/lab_filter.rs`) reads, so a held-out job can never become a lesson.
  One JSON per line: the job is the first user message in `messages`, or `prompt`, or `ask`. A line is scored when it
  carries `check` and `a` (the checks Your own benchmarks use: letter, number, contains, exact, pattern, declines,
  answers). Benchmarks shows "Held-out jobs" ticked like a pack; it always runs at least 3 rounds (at the variance
  run's temperature, 0.7, when the run's is 0) and the report shows each round's score and the swing. It is never
  put on the scoreboard.

## Waiting on the Models project (spec from Models)

1. The quality bar's exact numbers and what KLD / same-top thresholds apply: change `BAR` in `lab_quality.rs`.
2. The 65 held-out jobs and how each is scored (if not the my-pack checks, `held_out_pack` and `run_my_pack` change).
   Nothing imports them yet: the lesson guard thread or an import button writes the file.
3. Whether the 3 rounds run at temperature 0.7 or 0.
4. Which reference to prefer when both BF16 and Q8_0 exist (today: the parent file as it is).

## Not done (ask the owner before starting)

- Drift for the Forge's home ways (mix, stack, refusals) and for heal (the heal thread adds a drift call after its
  Lab test once this is on main).
- Screenshots of the new columns (`lightsmith-shot`).

## Tested

`cargo test --release --locked -p lightsmith-brain --test lab_run` (all 38, including the new "held-out jobs, three
rounds"; the ladder and make-job tests check KLD, same top, the bar and that the odds file is gone),
`-p lightsmith-brain --lib lab_` (lab_quality unit tests), `-p lightsmith-page-lab` (new table, bar line, swing and
drift lines). The full workspace verify runs in CI when the PR is marked ready.

Needs hardware: real llama-perplexity KLD output from Lamplight (the parser follows upstream llama.cpp's summary
lines; unproven in our lab, as we have yet to test), run time and disk use of the odds file on real models.

## Code map

- `crates/brain/src/MAP.md`: `lab_quality.rs`, `lab_ladder.rs`
- `crates/pages/lab/MAP.md`: `kit.rs`, `tools/ladder.rs`, `tools/evals.rs`, `tools/build.rs`, `tools/overview.rs`
