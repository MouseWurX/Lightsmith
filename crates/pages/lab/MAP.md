# crates/pages/lab: code map

The Lab page (`lightsmith-page-lab`): one tool per sub-item, listed in `src/tools/mod.rs`. Shared kit (calls, cards,
picks, badges): `src/kit.rs`. Lab changes merge when they work and a person can use them easily (AGENTS.md). This map covers the parts that
have been mapped so far; add your part when you change it.

## The page (`src/lib.rs`)

| What | Where |
|---|---|
| The tool list, drawn in the window's rail while the Lab is in front (main menu tucked into a strip) | src/lib.rs `LabPage::side_menu`, `in_rail` |
| The front tool; the tool list beside it only when the rail didn't draw it this frame (main menu showing) | src/lib.rs `LabPage::show` |

Tests: tests/page.rs `leaving_the_lab_and_coming_back_keeps_the_open_tool_and_follows_jobs_meanwhile`; pictures at 1280
and 1024 px with `SHOTS=dir cargo test --release -p lightsmith-page-lab --test shots -- --ignored`.

## Make a brain (Model builder, `src/tools/build.rs`)

| What | Where | Brain routes |
|---|---|---|
| Job cards, the five-step wizard, plan, estimate, Start, build jobs list, Compare | src/tools/build.rs `Build` | /api/lab/plan, /estimate, /start, /stop, /use, /compare, /save |
| Job cards' layout: one to three columns by width, text wrapped, a shared height per row | src/tools/build.rs `Build::jobs`, `job_columns` | |
| Job list and steps, templates, the recipe's shape | src/tools/build/recipe.rs | |
| Heal after a cut: "Heal this model" on a finished build job opens the form under it | src/tools/build/heal.rs `Heal` | POST /api/lab/heal/plan, /api/lab/heal |
| Train word table job card (runs on a rented card: stock file, full weights; or on this machine: student, teacher, count text, teacher engine options for Bob-Net; lessons or traces with the teacher data switch) and the held-out compare | src/tools/build/wordtable.rs `Table` | POST /api/lab/wordtable/plan, /api/lab/wordtable, /api/lab/wordtable/compare |
| WickTrim job card's own form (budget, drift reference, expert cuts, lesson set) | src/tools/build/wicktrim.rs `Wick` | POST /api/lab/wicktrim/plan, /api/lab/wicktrim |
| Forms drawn from a Models recipe spec: recipe state, settings (number, share, choice, switch, path), plan check, report | src/tools/build/spec_form.rs | GET /api/lab/specs (or the plan's `spec`) |
| Save result panel | src/tools/build/save.rs | /api/lab/save |
| Cutting in steps, REAP, Q2_K and Q2_0 for odd shapes, bits by part, methods not here yet (`NOT_YET`), the hand-off of a cut recipe to the Forge | src/tools/build/squeeze.rs | (in the recipe) |

Tests: tests/make.rs (wizard; `job_cards_stay_inside_the_page_at_1280_and_1024_px`), tests/wordtable.rs (Train word table), tests/heal_wicktrim.rs (heal and WickTrim; pictures with
`SHOTS=dir cargo test --release -p lightsmith-page-lab --test heal_wicktrim -- --ignored`).

## Forge (`src/tools/forge.rs`, `src/tools/forge/*.rs`)

The form that writes a Forge plan (`form.rs`, including `score` and each model's `from`) and `receive` for a cut
recipe from the Model builder. Tests: tests/forge.rs. Handoff: [cut-and-squeeze.md](../../../docs/handoffs/cut-and-squeeze.md).

## Steps and pipelines (`src/tools/steps.rs`)

| What | Where | Brain routes |
|---|---|---|
| Step cards, run forms, pipelines | src/tools/steps.rs `Steps` | /api/lab/steps, /step/{check,run,stop}, /pipelines, /pipeline/{save,go,skip} |
| Runs and Compare, with lineage rows (Method, Parent model, Lesson sets, Made from, Cost) | src/tools/steps.rs `compare_runs` | /api/lab/runs, /api/lab/lineage |
| Lesson ledger (training/heal split, passed/failed, use in runs, never-train) | src/tools/steps.rs `ledger_row` | /api/lab/lineage |
| Model provenance (what the model's file says, safety check, Hugging Face ancestry, Lab runs) and Compare's "Came from" row | src/tools/steps/provenance.rs; src/tools/steps.rs `Steps::provenance`, `look_up` | /api/lab/lineage (`models`), POST /api/lab/provenance/lookup |

Tests: tests/learn.rs (`steps_*`, including `steps_compare_shows_lineage_and_the_lesson_ledger` and
`steps_show_model_provenance_and_look_it_up`); picture: `SHOTS=dir cargo test --release -p lightsmith-page-lab --test lineage_shot -- --ignored`.

## Measure (quality checks)

| What | Where | Brain routes |
|---|---|---|
| Quantization ladder table: perplexity, KLD, same top token, the quality bar, `bar_line` | src/tools/ladder.rs | /api/lab/ladder, /api/lab (ladders) |
| Benchmarks: Held-out jobs (3 rounds, `swing_line`), packs, your own packs, scoreboard | src/tools/evals.rs, src/tools/evals/board.rs | /api/lab/challenge, /api/lab (heldOut) |
| A made model's drift from its parent (build run card, My Lab) | src/kit.rs `drift_line`; src/tools/build.rs; src/tools/overview.rs | |

Tests: tests/speed.rs (ladder table and bar), tests/evals.rs (swing and drift lines).

## Quality dials (`src/tools/dials.rs`)

| What | Where | Brain routes |
|---|---|---|
| Totals bar: size, bits a weight, drift ± with the base and bar files, verdict, jobs, result; drift by itself about a second after the dials stop; Measure the drift, Run the 12 quick jobs | src/tools/dials.rs `totals_card`, `auto_drift` | POST /api/lab/dials/estimate, /api/lab/dials/drift, /api/lab/dials/jobs |
| Dials: every part (base), groups (attention, feed-forward, experts), word-pair rows kept, heal, lookup | src/tools/dials.rs `dials_card` | POST /api/lab/dials/estimate |
| Model map (layers by kinds, tables on top, coloured by the newest sweep); a cell's dial; an experts cell's expert grid with cut switches and uses | src/tools/dials.rs `map_card`, `cell_card` | POST /api/lab/dials/estimate |
| Sweeps: lower or raise one, by layer, kind, one layer's parts or table rows kept | src/tools/dials.rs `sweep_card` | POST /api/lab/dials/sweep/plan, /api/lab/dials/sweep |
| Measured settings: Load, Name, compare two, Save as file | src/tools/dials.rs `runs_card`, `compare_table` | POST /api/lab/dials/name, /api/lab/dials/save |
| Pieces: stock widths made or to fill, trellis waiting, Free the disk; engine features (Lamplight asks) | src/tools/dials.rs `pieces_card`, `asks_card` | POST /api/lab/dials/fill, /api/lab/dials/clear |

Tests: tests/dials.rs (picture with `SHOTS=dir cargo test --release -p lightsmith-page-lab --test dials -- --ignored`).
Brain side: crates/brain/src/lab_dials.rs, lab_dials_run.rs. Handoff: docs/handoffs/quality-dials.md.

## Forge (`src/tools/forge.rs`)

| What | Where | Brain routes |
|---|---|---|
| Forge tab: methods, Forge runs, the family table (`families_table`), Start a run and the purchase card | src/tools/forge.rs | GET /api/lab/forge, /api/lab/protocol, /api/lab/train-families; POST /api/lab/forge/{card, allow, start, stop} |
| New Forge run form, Train the whole model first (`Train`, `train_ui`, `need_ui`) | src/tools/forge/form.rs | POST /api/lab/forge/plan, /save |
| Where a model or dataset comes from; a looked-up model sends arch, modelType, paramsB | src/tools/forge/source.rs | POST /api/lab/forge/hf |

Tests: tests/forge.rs (Forge and its neighbours), tests/train.rs (whole-model training and the family table; pictures
with `SHOTS=dir cargo test --release -p lightsmith-page-lab --test train -- --ignored`).

## Dataset filter (`src/tools/filter.rs`)

| What | Where | Brain routes |
|---|---|---|
| Set pick, pass/fail/not-scored counts, checks and their rule state, never-train switch, hand review queue (Right, Wrong, Clear) | src/tools/filter.rs `Filter` | POST /api/lab/filter, /api/lab/filter/mark, /api/lab/filter/never-train |

Tests: tests/filter.rs. Brain side: crates/brain/src/lab_filter.rs (see crates/brain/src/MAP.md).

## Sort into knowledge (`src/tools/sort.rs`)

| What | Where | Brain routes |
|---|---|---|
| Pick a facts pack or a folder of loose facts, the sorted pack's name and the brain; Start, Pause, Resume, Stop; the last things filed and where; the report | src/tools/sort.rs `Sort` | GET /api/lab/sort, POST /api/lab/sort, /api/lab/sort/control (crates/brain/src/lightwell_sort.rs) |

## Self-improvement (`src/tools/improve.rs`)

| What | Where | Brain routes |
|---|---|---|
| The model's history (what went live or was taken back, undo), what was tried with its tier and numbers, scheduling and cancelling a run, the stack (leave out, take back in), the lessons it made (remove), the trained add-on in use (one step back), the saved versions of each changed skill (use, undo one edit) | src/tools/improve.rs `Improve` | GET /api/improve, POST /api/improve/{schedule, skill} (crates/brain/src/improve.rs), lora (improve_lora.rs) |

Tests: tests/improve.rs, pictures: tests/shots.rs `self_improvement`. Handoff: docs/handoffs/self-improvement.md.

## Teach with parents (`src/tools/parents.rs`)

| What | Where | Brain routes |
|---|---|---|
| The child, the kinds of job, the parents (what each grades, or checks facts), the limit, what the run costs, Start | src/tools/parents.rs `Parents` | GET /api/lab/council, POST /api/lab/council/{check, start, allow} |

The run itself shows on Overview (kind `council`). Tests: tests/parents.rs. Handoff: docs/handoffs/lab-newer-tools.md.

## Before and after maps (`src/tools/maps.rs`)

| What | Where | Brain routes |
|---|---|---|
| The three models or files, keep list, Make, progress, the finished maps with their pictures | src/tools/maps.rs `Maps` | GET /api/lab/maps, POST /api/lab/maps/{make, stop, show, delete} |

Tests: tests/maps.rs. Handoff: docs/handoffs/lab-before-after-maps.md.

## Fit a big model (`src/tools/fit.rs`)

| What | Where | Brain routes |
|---|---|---|
| Model pick, Check, Start, the job table and its notes, Resume | src/tools/fit.rs `Fit`, `rows`, `notes` | GET /api/lab/fit, POST /api/lab/fit/{check, start, resume} |
| Use in chat: heal adapter, its strength, cold experts from the drive | src/tools/fit.rs `slots` | POST /api/lab/fit/{adapter, stream} |

Tests: tests/fit.rs. Handoff: docs/handoffs/lab-newer-tools.md.

## Rented jobs (`src/tools/rent.rs`)

| What | Where | Brain routes |
|---|---|---|
| The switch, the job form (model and GPU picks that grey each other out), Check, Rent and run | src/tools/rent.rs `form`, `gpu_no`, `model_no`, `best_gpu` | GET /api/lab/rent, POST /api/lab/forge/allow, /api/lab/rent/{check, start} |
| The jobs: progress, Download or Upload, Use in Lightsmith, Stop, Forget, log | src/tools/rent.rs `one`, `progress_line` | POST /api/lab/rent/{pick, use, stop, forget}; events `lab-rent` |
| A chat with the rented GPU, good and bad marks | src/tools/rent.rs `chat`, `Talk` | POST /api/lab/rent/{chat, mark}; events `rent-text` |

Tests: tests/rent.rs. Handoff: docs/handoffs/lab-newer-tools.md.
