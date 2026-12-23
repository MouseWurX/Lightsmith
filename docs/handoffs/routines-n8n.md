# Handoff: routines and n8n import in the Rust brain

Group 3 of the 22 December gap list: what the Routines page could not do on the Rust brain. Bob (4ac3ae6) is the
reference for features, not for wording.

## Where it lives (code map)

| Part | Bob | Rust |
|---|---|---|
| Import an n8n workflow | public/n8n-import.js importN8n; routines-routes.js bringIn | crates/brain/src/n8n_import.rs (new); routines.rs `bringIn` (with `start` to pick another start) |
| Routine steps: every tool the step list offers | brain-routines.js callTool; routine-nodes.js ROUTINE_TOOLS | routine_run.rs `tool_args`, `hand_step`, `run_tool` |
| "New email" and "Web page changes" starts | routine-run.js, email-read.js, page-watch.js | routine_run.rs `fired`; `Brain.mail` (lib.rs), so tests can hand in a fake mail server |
| "Ask the model" step with Ollama as the engine | brain-routines.js askBrain | routine_run.rs `ask_brain`, `ask_ollama` |
| Watch web pages: watch_page and the background look | page-watch.js | crates/brain/src/page_watch.rs (new); agent/run_tools.rs `run_one`; agent/live.rs `web`; more_tools.rs saves through the same lock |

Maps: crates/brain/src/MAP.md, crates/brain/tests/MAP.md; notes in crates/brain/PORT.md ("Running routines", "Routine tools").

## Where it stands

All ported. **Not yet checked in the app.**

Tests:
- n8n import: 107 made-up workflows give Bob's routine and report, apart from listed wording (tests/n8n_import.rs).
  Record again with `node crates/brain/tests/n8n/record.mjs <bob>/app > crates/brain/tests/golden/n8n-import.json`.
- Steps, page start and Ollama: tests/routine_runs.rs with fake folders, a fake page and a fake Ollama. Mail start: a
  unit test in routine_run.rs with the fake mail server. Watch web pages: unit tests in page_watch.rs.

Unproven in our lab, as we have yet to test: a real mail account, a real Ollama, workflows exported from a real n8n,
and convert or read steps with a real LibreOffice inside a routine.

## Different from Bob on purpose

- Steps get their fields under the names the tools read. In Bob, calculate, compare_files, search_files, query_data,
  make_chart, file_hands and convert_file steps lose fields the tool calls something else, so they fail or answer
  something other than what was asked.
- A formula in an n8n step that points at a value its start doesn't have stays marked as a formula to fix; Bob writes a
  reference that is always empty.
- Empty (null) rules in an n8n If or Switch step are skipped; Bob's import stops with a program error.
- A file with far too many steps is refused before it is worked through.
- An email that can't be opened still starts the routine, with its sender and subject.
- Page looks that fail are written to the logbook. No time limit on a reply from Ollama, only on connecting.

## Off by default

Watch web pages, Read email and Read calendar stay off until switched on, since they reach outside the computer (see
[default-on.md](../default-on.md)). A routine step or start that needs one says which switch.

## Next step

A person tries, in the app: import an exported n8n workflow, fix what the report lists, approve it and run it; a
routine started by a new email; one started by a page change; and "watch this page" in a chat.

## What failed on the way

- Finding a formula's step by walking back through a looped workflow never ended; the walk now keeps a list of the steps
  it has seen (`ref_past`, test `a_tangled_or_huge_file_ends`).
