# brain/src: code map

The Rust port of Bob's brain program. Route by route status: [../PORT.md](../PORT.md). The chat turn and agent loop:
[agent/MAP.md](agent/MAP.md). Routes and their groups (off by default until switched on): `lib.rs` `ROUTES`.

## The Lab (`lab*.rs`; group `lab-jobs` and the Lab read groups)

Changes to the Lab need the owner's review (AGENTS.md).

| File | What it holds |
|---|---|
| `lab.rs` | The Lab's read routes: recipe list, measures, brain scores, runs |
| `lab_view.rs` | GET /api/lab and the Playground pages that read brain files |
| `lab_pages.rs` | The step pages that only read files (/api/lab/steps, /protocol, /pipelines) |
| `lab_plans.rs` | What a job would do and what stands in its way (plan, estimate, checks) |
| `lab_writes.rs`, `lab_jobs.rs` | File-only POST jobs: recipes, Compare, the engine pick, the Forge start switch |
| `lab_run.rs` | The job runner: one Lab job at a time (POST /api/lab/start, /stop), its run in the run list, progress events, starting and stopping helper programs and servers, Peek inside's held engine |
| `lab_queue.rs` | The job queue and the check after engine updates |
| `lab_challenge.rs`, `lab_packs.rs`, `lab_quiz.rs` | Challenges, their packs, and the quiz every Lab brain takes |
| `lab_ladder.rs` | The Playground's size ladder |
| `lab_peek.rs` | Peek inside: questions with the expert trace, the expert switch, the usage map's job |
| `lab_usage.rs`, `lab_cut.rs` | The usage map's reads, cut recipes, and the Lab's own cutter |
| `lab_gguf.rs` | The Lab's GGUF reader and writer |
| `lab_steps.rs` | Free steps, the training protocol's steps and pipelines |
| `lab_home.rs`, `lab_home_run.rs`, `lab_merge.rs` | The Forge's home ways: mix, stack, take out the refusal habit, Try it first |
| `lab_library.rs`, `lab_export.rs`, `lab_survey.rs` | The lesson library, a set exported as a zip, the lesson builder's survey |
| `lab_guard.rs` | Guard rails practice, Save as lesson |
| `lab_play.rs` | The shape the Playground's and My Lab's jobs share: the checks before a job starts |
| `lab_learn.rs` | The Learn tab's experiments and Guard rails practice's sandbox turn |
| `lab_library_add.rs`, `lab_hf.rs` | The lesson library's Add a set; brains and sets on Hugging Face (public cards only) |
| `lab_senses.rs` | Give it eyes / Give it ears: finding and attaching a reader |
| `lab_turbo.rs` | The Playground's MTP page and its jobs |
| `lab_context.rs` | The Playground's long-context page and its jobs |
| `lab_diffusion.rs` | The Playground's diffusion brains: try and stop |
| `lab_full.rs` | Bring in a full-size brain (split parts joined) |

Tests: `../tests/lab_run.rs`, `../tests/lab_learn.rs`, `../tests/lab_library_hf.rs` (the jobs, with fake programs that write a heartbeat so a test can see every program stopped).

## Instant file search (`file_index/`; route `GET /api/core/find-files`, always on)

Lightsmith's own (Bob had none), off by default (config.json `fileSearch`). Details: [file_index/MAP.md](file_index/MAP.md).

| File | What it holds |
|---|---|
| `file_index/mod.rs` | The settings (`plan`), the background thread (`Service`, `shared`, `start_if_on`), the route (`get_route`) and the find_files tool (`tool`, `tool_on`) |
| `file_index/index.rs`, `fuzzy.rs` | The index and its search: fuzzy match, typos, ranking |
| `file_index/walk.rs`, `store.rs` | Walking the folders (only changed ones after the first walk) and the copy kept on disk |
