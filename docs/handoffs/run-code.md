# Handoff: run_code (Code sandbox)

Ask A1 from the Models project in [between-projects.md](between-projects.md). Branch `claude/project-thread-qup4xa`.
The owner said take it (7 Dec).

## What it is

One tool, `run_code`: the assistant runs a short Python, JavaScript or Lean program and reads what it prints. The
name, inputs and result wording follow the Models project's lesson contract (MouseWurX/Bob
`app/model-lab/science/tools.json`, version 1), so a model taught on those lessons calls it here unchanged. The schema
in `crates/brain/src/agent/run_code.json` is the contract's, sent word for word (not tidied like Bob's tools).

It is offered only when the existing setting **Code sandbox** (`sandboxCode`, Settings, Tools) is on. Off by default.
Then it sits with the core tools, in place of Bob's sandbox group and its run_in_sandbox (`Groups::with_run_code`;
the toolbox itself stays Node's, so the golden toolbox test is unchanged).
Turning it on now saves (it used to answer "Lightsmith has no sandbox for code yet").

## How it runs

- Everything lives in `<Bob's home>/sandbox`. Each call empties `sandbox/scratch` and runs there.
- Python: Lightsmith's own virtual environment (`sandbox/python`) with numpy, scipy, sympy, pint, rdkit, biopython and
  qutip, installed on the first Python call. Needs Python 3 installed (on Windows, the `py` launcher or `python`).
- JavaScript: the installed Node.js, as a CommonJS file.
- Lean: a Mathlib project (`sandbox/lean/sandbox`, made with `lake new sandbox math`, then `lake exe cache get` and
  `lake build`) on the first Lean call. Needs Lean installed with elan (`lake` on the PATH or in `~/.elan/bin`).
- First installs run in the background. A call waits up to 60 seconds for one; past that it answers "Error: ... is
  being set up for the first time ..., try again shortly". Logs go to `sandbox/<language>-setup.log`.
- `tests` is added after `code` in the same file, so asserts see the program's names.
- Limits: 60 seconds (Lean 300). The program and everything it started are stopped (process group on Mac and Linux,
  `taskkill /T` on Windows).
- Results, as the contract says: printed output cut to the last 4,000 characters; errors start "Error:" with the last
  2,000 characters; Lean answers "Lean accepts it." plus any #eval output; a proof with `sorry` or a new `axiom` is an
  error. Two additions Models was told about on the between-projects page: "(It printed nothing.)" when nothing was
  printed, and the setting-up and not-installed errors above.

## Not a security wall

"No internet" is a guard: Python and JavaScript start with their network functions replaced by ones that fail. Code
that loads native modules could get round it, and the program can read and write anything the person's account can.
Lean is not guarded. Unproven in our lab, as we have yet to test it as a security boundary. A real OS sandbox
(containers, Windows AppContainer, macOS sandbox-exec) is a later step and needs the owner's say.

## Tested

- 9 unit tests in `crates/brain/src/agent/run_code.rs` (a fake computer): output cuts, errors, time limit, Lean sorry and
  axiom, bad calls, setting up.
- By hand on Linux (cloud): JavaScript printed `1,4,9`; `fetch` failed with the guard's error; `while(true){}` was
  stopped at 60 s with no process left; Python first call made the environment and installed all seven libraries
  (about 9 s with a warm download cache), sympy gave 9 and the tests ran; `urllib` failed with the guard's error;
  Lean answered "not installed" (no Lean there).
- Full workspace build and tests: see the pull request.
- Not yet checked in the app. Not tried on Windows or Mac, and Lean with Mathlib not tried anywhere yet.

## Next step

1. A person turns on Code sandbox on the desktop and asks for a sum, a short script and a Lean proof in chat.
2. Lean on the desktop: first call downloads Mathlib's cache (several GB); check it finishes and later calls are quick.

## Code map locations

- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md), "The live loop" table: run_code row.
- `crates/brain/src/agent/run_code.rs` (the tool), `tools.rs` (`with_run_code`, `run_code_schema`), `run_tools.rs` (summary,
  dispatch), `handoff.rs` (a look tool), `run_code.json` (schema), `crates/brain/src/settings_write.rs` (the setting saves).
- [crates/brain/PORT.md](../../crates/brain/PORT.md): the sandboxCode note under settings writes.
