# Lab recipes from the Models project

Some Lab methods are built by two projects. Lightsmith builds the screen and the job (form, Start, Stop, progress,
report, the run list, Use this model). The Models project sends the method itself as a recipe. Heal after a cut and
WickTrim work this way now, and so does WickBook; more squeeze methods (GPTQ, trellis) can follow.

## Where a recipe goes

A recipe is a spec file, `brain/specs/<id>.json`, compiled into the brain. To try one on a real machine before it
ships, put a file of the same name in the Lab folder's `specs/` (`<data>/lab/specs/heal.json`): it wins over the
built-in one, and the page says where it came from. The code: `brain/src/lab_spec.rs`.

Until `ready` is true the page shows "Waiting for the recipe" with the spec's `waiting` words, and Start is refused.

## The spec

```json
{
  "id": "heal",
  "ready": true,
  "version": "2026-12-10",
  "waiting": "Words shown while ready is false.",
  "stepLabel": "Heal scales and norms",
  "lessons": "required",
  "card": true,
  "program": { "tool": "llama-heal" },
  "args": ["--squeezed", "{squeezed}", "--full", "{full}", ["--lessons", "{lessons}"], "--wiki", "{wikiShare}",
           "--out", "{out}", "--report", "{report}"],
  "settings": [
    { "id": "wikiShare", "label": "Neutral text share", "kind": "share", "min": 0, "max": 0.5, "step": 0.05,
      "default": 0.25, "hint": "Shown under the field." }
  ],
  "notes": ["Shown under the plan."]
}
```

- `program`: `{ "tool": name }` is a program in the Lab's engine folder (beside llama-quantize). `{ "path": file,
  "with": launcher }` is a file beside the spec (or a full path), started by `with` (for example `python`) when given.
  The engine server itself is never started this way.
- `args`: each string is one argument. A list is a group, left out whole when any `{field}` in it is empty.
  A `{switch?}` word in a group makes the group depend on that switch: on, the word adds nothing and the rest is
  kept; off, the whole group is left out (WickBook's "Speed first": `["{speedFirst?}", "--widths", "d4b8,d2b8",
  "--shared-signs", "true"]`).
  An unknown `{field}` stops the plan with a clear problem.
- `settings`: kinds `number` (min, max, step, unit), `share` (0 to 1, shown as a percentage), `choice` (`choices`:
  `[{ id, label }]`) and `switch`. Each becomes a `{field}` by its id. Values are kept in range.
- `lessons`: `required`, `optional` or `none`. A heal refuses a set marked never train (a `NEVER-TRAIN` file in the
  set's folder). WickTrim only measures on a set, so it may read one.
- `card`: whether it needs the graphics card (the chat model is unloaded first, after asking).

## Fields the Lab gives

| Method | Fields |
|---|---|
| heal | `squeezed` (the build job's file), `full` (the model it was made from), `lessons` (lessons.jsonl path), `out` (`<squeezed>-healed.gguf` beside it), `report`, `work` (a folder for the program), `name` |
| wickbook | `model` (the full-size file), `lessons`, `quantize` (llama-quantize in the engine folder), `llamacpp` (empty), `out` (`<Lab models>/wickbook/<slug>/<slug>.gguf`), `report`, `work`, `name` |
| wicktrim | `model` (the full-size file), `budgetGB`, `budgetBytes` (GB x 1024^3), `against` (`bf16` or `q8_0`), `cuts` (`true`/`false`), `lessons`, `out` (a folder for the WQH files), `report`, `work`, `name` |

## What the program does

- Prints `progress <0..1>` (or `progress 42%`) and `step <words>` lines on standard output; the page shows them.
  Other lines go to the job's log.
- Writes its report as JSON to `{report}`: `summary` (lines shown on the job card) and `table` (`{ head, rows }`,
  shown as a grid) are drawn; anything else is kept in the run's report.
- Heal writes the healed GGUF to `{out}`; the Lab then runs its own test on it. WickTrim writes `.wqh` files into
  `{out}`. WickBook writes its preview to `{out}` and the packed file beside it; its report names them (`file`,
  `wickbookFile`, `preview`, `bits`, `realSizeGB`), and the Lab writes a model card (`README.md`) in that folder
  with the source model's real parameter count.
- Exits 0 when done. Any other exit fails the run with the last lines of its error output. Stop ends it.
