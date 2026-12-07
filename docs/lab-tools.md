# The Lab's tools for the assistant

Ask A2 from the Models project in [handoffs/between-projects.md](handoffs/between-projects.md): which Lab tools the
assistant can call, with names and inputs, so model-making lessons can teach the model to drive the Lab.

## Today: none

The assistant can't call any Lab tool yet. The chat's tools are in `brain/src/agent/tools.json` and none of them
reaches the Lab. Bob had none either. Everything the Lab does runs from the Lab screens, through the brain's web routes
(`brain/src/lib.rs`, `ROUTES`, groups `lab-*` and `forge*`).

So lessons should not teach Lab tool calls yet. When Lightsmith adds them, this file lists them with the exact names
and inputs, and the between-projects page says so.

## What the tools would wrap

These are the Lab's own actions as the screens call them today, with their main inputs. They are the starting point
for the tools, not the tools: the names and inputs below are routes and fields, not a contract.

| Job | Route | Main inputs | Code |
|---|---|---|---|
| Plan a make-it-smaller job (what it does, what stands in the way) | POST /api/lab/plan | `recipe` | lab_plans.rs |
| Estimate time, disk and cost | POST /api/lab/estimate | `recipe` | lab_plans.rs |
| Make it smaller: cut experts, drop sight or hearing, quantize, test | POST /api/lab/start | `recipe`, `unload` | lab_run.rs, lab_cut.rs |
| Stop the running job | POST /api/lab/stop | none | lab_run.rs |
| See runs and their state | GET /api/lab/runs, GET /api/lab | none | lab.rs, lab_view.rs |
| Plan a home way: mix two brains, stack layers, fewer refusals | POST /api/lab/home/plan | `kind` (mix, stack, refusals), `form` | lab_home.rs |
| Run a home way | POST /api/lab/home/start | `kind`, `form`, `unload` | lab_home_run.rs, lab_merge.rs |
| Which experts a job uses (usage map, Peek inside) | POST /api/lab/usage, /peek, /peek/ask | brain id, lesson set | lab_usage.rs, lab_peek.rs |
| Keep list from the usage map | POST /api/lab/recipes/apply | brain, budget, lesson set | lab_usage.rs |
| Heal or teach back (Forge plan, rented) | POST /api/lab/forge/plan, /forge/save | the Forge card | forge.rs |
| Run a Forge step or a whole pipeline | POST /api/lab/step/run, /pipeline/go | step or pipeline id | lab_steps.rs |
| Score a brain (Challenges) | POST /api/lab/challenge | brain, packs, repeats, seed | lab_challenge.rs |
| Use a made brain in chat | POST /api/lab/use | run id | lab_jobs.rs |

A make-it-smaller `recipe` (lab_jobs.rs `clean_recipe`):

- `name`, `from` (the brain to start from), `template` (a method template, or empty)
- `lessons`: `kind` (none, file, chats, set), `file`, `set`, `chunks` (20 to 2000, default 200)
- `smaller`: `sight`, `hearing` (drop them), `cut` (`how`: busiest, file or cover; `keep` 1 to 1024 experts; `file`;
  `fold`; with cover, `cover` 0.9, 0.95 or 0.99 and `strong` skills), `files` (the quantized types to write),
  `measure`, `try`, `tryStop`
- `test`: `compare` (default true)

A mix `form`: `name`, `a`, `b`, `how` (even, slerp or ties), `parent` (ties only), `lean`. A stack `form`: `name`, `a`,
optional `b`, `ranges`. Fewer refusals: `name`, `from` and its own fields (lab_home.rs `clean_refusals`).

## How it would become tools (not started)

A short set of tools in one group, for example plan, start, status and stop for each kind of job, each answering in
plain words what it did and what stands in the way. Starting a job that spends money (a rented step) asks first, as
every outside cost does. This is new work on the Lab, so it needs the owner's go and the owner's review (AGENTS.md).
