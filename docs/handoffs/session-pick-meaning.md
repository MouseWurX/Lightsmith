# Handoff: session picking and matching by meaning (Rust brain, slice 8)

Slice 8 of `/mnt/project-files/rust-only/slices.md` (the project's shared plan): pick_session and matching tools by
meaning, so the Rust brain no longer refuses either. Built on PR 140's branch (sessions), since pick_session needs the
sessions it ported.

## Places in the code map

- `crates/brain/src/agent/auto_session.rs` (new): auto-session.js. `decide_pick`, `switch_line`, `switched_note`,
  `prompt_line`, `read_card` (nvidia-smi), `idle_session`, `save_pick`, `start_timer` and `idle_check`.
- `crates/brain/src/agent/meaning.rs` (new): loop-help.js tool groups by meaning, recall.js MemoryVectors, embed-prefix.js.
  `live` (the embedding model through `library_embed::engines().start_embed`), `within` (the 1.5 s wait),
  `meaning_groups`, `group_vectors`, `memory_vectors`, `fill_memory`.
- `crates/brain/src/agent/recall.rs`: `recall_by` (meaning or words), `pick_memories_by`, topic notes by meaning.
- `crates/brain/src/agent/howtos.rs`: `find_match_by`, `give_meaning`, `set_vec`; `answer` takes the settings.
- `crates/brain/src/agent/tools.rs`: `tool_set` (only Qwen hides pick_session now), `usable_groups`, `Groups::add_meaning`.
- `crates/brain/src/agent/flow.rs`: Driver `switch_to` / `switched_to`, run_on's run again after a switch, the round's
  "(Not done yet: you are switching session first.)", `session_low_ctx`, the session's name in the status line.
- `crates/brain/src/agent/live.rs`: the `pick_session` tool, run_job (embedding, meaning groups, the switch at the job's end),
  `auto_switch`, wake at the session's size.
- `crates/brain/src/agent/prompt.rs`: the session line for families that get the tool. `house.rs`: switch lines without
  session icons; no longer strips pick_session from Bob's recordings.
- `crates/brain/src/lib.rs`: the desk starts the idle session timer.
- Tests: `crates/brain/tests/prompts/cases.json` and `crates/brain/tests/golden/prompts/pick-session.json` (recorded against Bob
  4ac3ae6); tests/live.rs `merge_reruns`; tests/prompts.rs LIVE_ONLY entry and the meaning-groups check.

## Where it stands

- Verify command passes locally (see the pull request). All 125 live recordings match Bob, with the new pick-session
  case: a Gemma 4 brain picks Office for a plan, the turn ends with the switch line, the session is saved as Bob's
  pick, the brain is let go, and the same job runs again in Office at 64K with the hidden note; a later pick of Art
  for a non-picture ask is refused as Bob refuses it.
- Matching by meaning is covered by unit tests with a fake embedding model and by hand-worked scores; it has not run
  with a real embedding model (unproven in our lab, as we have yet to test).
- Not yet checked in the app.

## Deliberate differences from Bob

- Switch lines have no session icon (no emoji anywhere).
- Bob fills memory line vectors in its idle housekeeping round; Lightsmith fills the missing ones in the background
  right after a turn's look-up, up to 256 at a time.
- Qwen brains still don't get pick_session, as in Bob (tool-sets.js), so on Lightsmith's usual brains nothing changes
  in the prompt.

## Next step

- A person checks it in the app: with a Gemma brain and Auto session on, ask for a long report and watch the session
  change and come back to Normal after two quiet minutes; with housekeeping on and nomic-embed-text downloaded, check
  that "paint me something" adds the pictures group.
- The embedding model shares the knowledge library's embed server; if `knowledgeEmbedModel` names a different model,
  the two take turns loading. Worth one shared pick later.

## What failed on the way

- The first live replay split the run-again across two recorded turns at a timing-dependent point; `merge_reruns`
  folds a bare follow turn into the turn before it.
