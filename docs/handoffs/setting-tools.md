# Handoff: the five setting tools in the Rust brain

The tools behind the Receipt tracker, 3D parts, Advanced workshop, Pictures to 3D and Discord settings, ported from
Bob 4ac3ae6. Before this, calling any of them stopped the turn with "not ported yet".

## Where it is in the code map

- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): receipts.rs, parts3d.rs, workshop_list.rs, workshop_run.rs, model3d.rs;
  live.rs `make_3d_part`, `make_3d_model`, `Desk::set_box`; run_tools.rs (workshop_list, discord_mod, summaries);
  flow.rs `mend_calls` (NOT_OFFERED); house.rs (wording pairs).
- setup.rs `find_openscad`, `model3d_ready` (now crate-visible).
- [crates/brain/tests/MAP.md](../../crates/brain/tests/MAP.md): prompts.rs now applies house.rs wording to recorded tool results and
  saved chats; live.rs gives the desk a test locked box.

## What works

- **spending_sheet** (receipts.js): add, list, totals. The sheet (data/spending.json) is sealed with the locked box
  (secret_box.rs) with a fresh IV each save. Off: a plain "turn it on" answer. A profile's sheet answers "not ported".
- **make_3d_part** (parts3d.js): the recipe is checked (no import, surface, include or use), OpenSCAD runs in an empty
  temp folder with no environment keys, two-minute limit, Stop ends it. STL and recipe go in the painter folder, on
  the made list and into the 3D viewer. No OpenSCAD: the download card (offer_setup openscad).
- **workshop_list** (workshop.js listWorkflows): ComfyUI "Export (API)" files in inn/workshop, sorted by name.
- **workshop_run** (brain-making.js runWorkshop, workshop.js runWorkflow; workshop_run.rs): reference pictures found
  by making.rs pick_refs, the card freed first, the prompt (with the eyes' looks), negative, Load Image uploads and
  new seeds filled in, ComfyUI on 127.0.0.1 polled until done (Stop interrupts it), results copied into the painter
  folder and shown in the chat.
- **make_3d_model** (model3d.js): the picture must be inside the painter folder or the inn; TRELLIS.2 runs through
  Bob's runner (bob-trellis.py, beside Bob's app) in the 3D workshop's Python, offline. Not set up: the set-up card.
- **discord_mod**: answers that Keep order is off, or works on the running bot's queue (since 22 Dec 2026, see
  [telegram-discord-accounts.md](telegram-discord-accounts.md)). Discord stays off by default (it sends data out).
- A call to a tool in no group the job has now goes back unrun with Bob's NOT_OFFERED words instead of stopping the
  turn.

## Tests

Recorded against Bob 4ac3ae6: receipt-sheet, receipt-off, part-3d, workshop-list, workshop-run, model-3d,
discord-mod-off.
`cargo test -p lightsmith-brain --test prompts --test live` passes; unit tests in each new file.

## Not done, and why

- workshop_run's run against a real ComfyUI is untested (the recording covers a missing workflow, ComfyUI not
  running and a missing reference).
- **The Discord bot** (discord-mod.js engine, Discord gateway) was ported on 22 Dec 2026: [telegram-discord-accounts.md](telegram-discord-accounts.md).
- A computer with no locked box (no Bob before) can't save receipts: Lightsmith never makes a box yet.
- OpenSCAD and TRELLIS.2 runs are unit-tested with fakes only. Not yet checked in the app (needs OpenSCAD installed,
  and an NVIDIA card with the 3D workshop set up).

## Next step

Check make_3d_part (OpenSCAD) and workshop_run (ComfyUI) on npc in the app.
