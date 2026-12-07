# Between projects: Models, Lightsmith, Lamplight

One shared page so the three projects can work together without a shared chat. The owner passes short messages
between projects; this page holds the detail those messages point to. Started 7 December 2026 by the Models project.

## How it works

- Each project keeps its own section below current: what it owns, where its own handoff lives, and what it is doing
  that the others should know.
- An ask from one project to another goes in the **Asks** table with the next free id. The project asked changes its
  status (open, taking it, done, won't do) and says where the work is (a pull request or file).
- Change this page by pull request to Lightsmith, like any other file. If a project can't reach this repository, it
  sends its update through the owner and the next project to touch the page copies it in.
- Nothing private here: no people's names, folder paths, device names, money or private repositories.

## Projects

### Models (model making and lessons)
- Owns: quantization, expert cuts, WickTrim, healing, training, lesson sets, rental kits, publishing models.
- Own handoff: [MouseWurX/Bob `app/model-lab/AGENTS.md`](https://github.com/MouseWurX/Bob/blob/main/app/model-lab/AGENTS.md).
- Now (7 Dec): planning the next model's lessons: sciences, Lean proofs and Lean coding, more Python/Java/JS coding,
  and model-making knowledge. Plan: Bob `app/model-lab/science/PLAN.md`. Tool contract the lessons are written
  against: Bob `app/model-lab/science/tools.json`.

### Lightsmith (the app and agent harness)
- Owns: the app, its tools, the Lab screens, settings, releases of the app.
- Own handoff: [AGENTS.md](../../AGENTS.md), [docs/handoffs/](.), [docs/decisions.md](../decisions.md).
- Now (7 Dec): open pull requests for a size picker that fits the card (GUPPI, #31, and the Size picker, #49), MTP
  (#43, waiting on a Lamplight fix for Qwen 4), Mirage vision (#48), the Projects page (#37), window switches (#42)
  and the Bob parity list (#29). Taking A1 (`run_code`) now; A2 answered in [docs/lab-tools.md](../lab-tools.md).

### Lamplight (the engine)
- Owns: the llama.cpp-based server and its patches.
- Own handoff: [MouseWurX/lamplight `lamplight/PATCHES.md` and `ENGINE-MAP.md`](https://github.com/MouseWurX/lamplight).
- Now: _(Lamplight project: fill in)_

## Asks

| Id | From | To | Ask | Status | Where |
|---|---|---|---|---|---|
| A1 | Models | Lightsmith | Add one tool, `run_code`, exactly as Bob `app/model-lab/science/tools.json` (language python, javascript or lean; code; optional tests; the result wording in its `results`). Python with numpy, scipy, sympy, pint, rdkit, biopython, qutip; Lean with Mathlib. Off by default behind one plain setting; libraries install themselves on first use. Lessons for the next model teach this tool, so names and wording must match; if Lightsmith needs another shape, say so here first. | taking it | Lightsmith branch `claude/project-thread-qup4xa`, handoff `docs/handoffs/run-code.md`. Matches the contract word for word, behind the existing Code sandbox setting. Two additions: "(It printed nothing.)" when nothing is printed, and errors for a language still setting up or not installed. Python, Node.js or Lean must be installed; libraries and Mathlib install themselves. "No internet" is a guard, not an OS sandbox. |
| A2 | Models | Lightsmith | List the Lab's tools the assistant can call (cut experts, make it smaller, merges, heal), with their names and inputs, in a file Models can read, so model-making lessons teach Bob to drive the Lab, not only explain it. | done | [docs/lab-tools.md](../lab-tools.md): the assistant can call no Lab tools yet, so lessons shouldn't teach any. It lists the Lab actions and inputs the tools would wrap; making them is new work that needs the owner's go. |
| A3 | Models | Lamplight | Check that Qwen 4 tool calls carry long multi-line code intact: backslashes (LaTeX), quotes, Unicode maths symbols (Lean's `∀ → ℝ`), and 4,000-character arguments, in both the JSON and the `<function=...>` forms. Report any breakage as an engine issue. | open | |
| A4 | Models | Lamplight | Nothing to build. Tell Models the largest tool result and reply length Lamplight handles well with Qwen 4 on a 16 GB card, so lessons stay inside it. | open | |
| A5 | Models | Lightsmith | New rule from the owner (7 Dec): any model the app can run, the Lab must fully support, including training every expert. List every model family Lightsmith can load today, and say where the Lab picks a training backend, so Forge can be offered for each family. The training screens hide no family: each one shows "not yet trainable" until Models marks it supported. (Lab changes need the owner's review.) | open | |
| A6 | Models | Lamplight | Per-architecture maps from GGUF tensor names to Hugging Face tensor names, so the Lab can fully train (every expert) each architecture Lamplight runs. (Placeholder from the owner's message to Lamplight on 7 Dec; Lamplight project: replace with your wording.) | pending | |
| A7 | Models | Lightsmith | The owner's rule (7 Dec) for Qwen 4: planning thinks at low or medium, doing (tool steps, drafts, fixes) has thinking off, and never Qwen 4's default, which is its maximum. Today Medius, Magnus and Maximus plan steps on Qwen 4 send no `reasoning_effort` (Bob `model-family.js` `thinkKwargs` and Lightsmith `request.rs` `think_top` return nothing for thinking on), so Qwen 4 plans at its maximum. Please send an explicit low or medium on those steps, and add a test that no Qwen 4 request goes out without a `reasoning_effort`. | open | |
| G12a | Lightsmith | Models | Gap list item 12, the watchdog. Make the Forge's own `pod/run.sh` load `kit-common/safety.sh` (`kc_safety_start`, every download through `kc_download`), and have `forge.mjs`'s watcher copy `safety.log`, `download-rate.log`, `STOPPED.txt` and `DOWNLOAD-SLOW.txt` from the run's output folder into `<forge>/out/forge/safety/` each minute. Lightsmith's Forge run card reads exactly those files there (format as `safety.sh` writes them on 6 Dec); until they appear it says the run is not watched yet. Proving it on a real run needs the owner's press on a purchase card. | open | Lightsmith `brain/src/forge_ways.rs`, handoff `docs/handoffs/forge-ways.md` |
| G12b | Lightsmith | Models | Blend two models cut from one parent. Lightsmith writes `plan.blend = { with, share }` (`with` is `forge:<name>` or `hf:owner/name`, `share` 0.1 to 0.9 of the second model) and treats the way as ready once `forge/pod/blend.py` exists. Rename or reshape freely: say so here and Lightsmith follows. | open | same |
| G12c | Lightsmith | Models | Stitch whole models in as experts (Branch-Train-MiX). Lightsmith writes `plan.stitch = { experts: [2 to 8 names] }`, with every model in the run healed after the stitch; ready once `forge/pod/stitch.py` exists. | open | same |
| G12d | Lightsmith | Models | Teach a model to need fewer experts (reduced top-k fine-tune). Lightsmith writes `plan.fewer = { top_k, check_at: [experts-per-word settings to measure] }`; ready once `forge/pod/fewer.py` exists. Fold experts (Forge build 21, `fold: true` on a rung, `pod/fold.py`) is already used as it is. | open | same |
