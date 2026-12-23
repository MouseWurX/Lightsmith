# The Lab's tools for the assistant

Ask A2 from the Models project in [handoffs/between-projects.md](handoffs/between-projects.md), and item 7 of the
Models project's Lab gap list: which Lab tools the assistant can call, with names and inputs, so model-making lessons
can teach the model to drive the Lab. This file is the contract. The schemas themselves are in
`crates/brain/src/agent/lab_tools.json`; a lesson should copy them from there.

## Status

Built, off by default (Lightsmith pull request "Lab tools in chat"). Not yet checked in the app.

- Setting: **Lab tools in chat** (Settings, Tools, under advanced; search finds it by name; config.json `labChat`). Off by default. Read at every chat turn.
- When on, the six tools below are offered at the front desk, right after the core tools, every turn. No `use_tools`
  group is needed.
- They work only where Lightsmith runs the Lab itself (bob-core `--rust` with the Lab's groups: `lab-live`,
  `lab-plans`, `lab-jobs`, `forge-writes`). Where the Lab is still Node's, every tool answers "The Lab isn't running
  in Lightsmith on this computer yet" and changes nothing.

## The tools

| Tool | Reads or changes | Inputs | What it does | Lab route(s) |
|---|---|---|---|---|
| `lab_status` | reads | none | The running job and its step and progress, the queue, the 5 newest runs, the models the Lab can start from (ids), the lesson sets (ids) | GET /api/lab |
| `lab_form` | reads | `kind`, `form` | Checks a filled Lab form without starting anything: problems first, then steps, notes, and the time estimate here | POST /api/lab/plan and /estimate (make), /api/lab/home/plan (mix, stack, refusals), GET /api/lab (challenge) |
| `lab_start` | changes | `kind`, `form`, optional `label` | Checks the form, then puts the job in the Lab's queue. The queue starts it when the chat is done and the Lab is free | POST /api/lab/queue |
| `lab_stop` | changes | optional `queued` | Stops the running job, or takes a waiting entry out of the queue | POST /api/lab/stop, /api/lab/queue |
| `lab_report` | reads | optional `run` | One run's state, steps, notes, report and outputs; newest run when left out | GET /api/lab, /api/lab/runs |
| `forge_plan` | changes (with `save`) | `form`, optional `save` | Writes a Forge plan and checks it; with `save` true and no problems, saves it to the Forge tab for the owner | POST /api/lab/forge/plan, /forge/save |

`kind` is one of `make` (make a model smaller), `mix`, `stack`, `refusals` (fewer refusals) or `challenge` (score a
model).

### The forms

The same fields the Lab screens send; the routes check them, so a lesson should expect their own problem messages.

- `make` (lab_jobs.rs `clean_recipe`): `name`, `from` (a model id from lab_status), `template`; `lessons`: `kind` (none,
  file, chats, set), `file`, `set`, `chunks` (20 to 2000, default 200); `smaller`: `sight`, `hearing` (drop them),
  `cut` (`how`: busiest, file or cover; `keep` 1 to 1024 experts; `file`; `fold`; with cover, `cover` 0.9, 0.95 or 0.99
  and `strong` skills), `files` (the quantized types to write), `measure`, `try`, `tryStop`; `test`: `compare`
  (default true).
- `mix`: `name`, `a`, `b`, `how` (even, slerp or ties), `parent` (ties only), `lean`.
- `stack`: `name`, `a`, optional `b`, `ranges`.
- `refusals`: `name`, `from` and its own fields (lab_home.rs `clean_refusals`).
- `challenge`: `from`, `packs`, `repeats`, `seed`.
- Forge `form` (forge.rs `forge_plan`): `run` (a name), `base` (a Forge plan id), `rungs`, `lessonSets`, `lessonParts`,
  `quants`, `strong`, `heal`, `ways`, `thinking`, `note`. `hours_max` and `dollars_max` are ignored (below).

### What a good call sequence looks like

1. `lab_status` to learn the model ids and lesson set ids.
2. `lab_form` with a filled form; fix each problem it names and call it again until it says "The form is ready".
3. `lab_start` with the same form. The answer gives the queue id.
4. On a later turn, `lab_status` to watch it, `lab_report` to read the result, `lab_stop` to stop it.

## Money and the owner's press

Nothing the assistant can call spends money or rents a machine:

- The tools can reach only the nine routes listed in `lab_tools.rs` `ROUTES`. A test checks that none of them is a
  rented-machine route (`/api/rent/*`), the Forge start switch (`/api/lab/forge/allow`), or a step, protocol or
  pipeline run, and that any other route is refused before it is called.
- Every job the tools queue runs on this computer, free.
- A Forge plan is always written with its time and spending caps at 0 (`hours_max`, `dollars_max`), whatever the
  model sends. A plan with caps at 0 can be read and saved but never started. The owner sets the caps and presses
  Start in the Forge tab, which also needs "Workshop: start paid runs" on.

## Why jobs are queued, not started

During a chat turn the chat model is on the graphics card. A Lab job started then would either fail its card check
or unload the model mid-reply. So `lab_start` uses the Lab's queue, which waits until the assistant is idle and the
Lab is free, then starts the job the same way the Lab screen's Start button does (unloading the chat model, as every
queued job does). The queue now takes `make` and `home` entries as well as Node's `challenge`, `ladder` and `watch`.
If the queue is paused in the Lab, the job waits there and the tool says so.

## Not covered yet

- Lab gap items 1 to 6 (lesson filter, guards, KLD, the held-out test, heal, WickTrim) have no jobs yet, so no tools.
  Each gets a tool here when its job exists.
- Peek inside, the usage map, Learn, Diffusion and the Forge's own steps are not offered as tools.
- Events: the tools don't stream a job's progress into the chat; `lab_status` is asked again.
