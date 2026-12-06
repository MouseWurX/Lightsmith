# Handoff: automation plugins (Email, Calendar, Office, Files, Web)

Branch `claude/project-thread-mih5y7` in MouseWurX/Lightsmith, and the catalog copy on the same branch name in
MouseWurX/Lightsmith-plugins. Updated 6 December 2026.

## Code map locations

- [pages/plugins/src/views/automations/MAP.md](../../pages/plugins/src/views/automations/MAP.md): the view, its state,
  the five plugins and their routines, and the tests.
- `pages/plugins/src/views/mod.rs`: `automations` in `KNOWN` and `make`.
- `pages/plugins/src/bin/make-catalog.rs` `ORDER`, `pages/plugins/catalog/catalog.json`, and the shipped-catalog test
  in `pages/plugins/src/tests.rs`.
- `brain/tests/automation_plugins.rs`: the routines checked against the brain.
- `ui/line-icons.js`: the `mail` icon.
- When `pages/plugins/MAP.md` exists (Everyday, #36), add an `automations` row to its Views table pointing at the
  MAP above.

## Where it stands

- Built: one shared `automations` view and five catalog plugins, 16 routines in all. Not installed by default (off).
  Each card shows what the routine does and what it needs; a few blanks (a time, a folder, a sender) are filled in on
  the card; Add to Routines sends `POST /api/routines { bringIn }`, which saves it switched off and waiting for the
  person's OK in the Routines editor.
- Routines ship in the brain's own routine format, not n8n's. Bob's n8n import turns about 44% of n8n steps into
  boxes (app/docs/ROUTINES.md at aedd765) and the Rust brain doesn't port it yet (answers 501); the own format comes
  in exactly on both brains and is checked by the same rules the editor uses. People can still bring in their own
  n8n workflows through the Routines page.
- Tested on Linux in the cloud: `cargo test --release --locked -p lightsmith-page-plugins` and
  `-p lightsmith-brain --test automation_plugins` pass. Pictures from `tests/shots.rs`.
- **Not yet checked in the app.**

## Rules kept

- No credentials: email and calendar routines use the account the person connects in Settings; the plugins only ask
  for the `brain` permission. Email routines keep to the brain's mail lock (only tools allowed after email).
- Nothing sends email, deletes or moves files; tidy is undoable. Facts are never trained in.

## Next steps

1. Merge the Lightsmith PR once CI passes, then the plugins repo PR (never the other way round). Whichever of this,
   Everyday (#36) and TACCO (#34) merges later rebases `ORDER`, `KNOWN`, the catalog test list and regenerates
   `catalog.json` with `lightsmith-make-catalog`, then copies it to the plugins repo.
2. A person installs each plugin in the running app against Bob's brain in the kit, adds a routine, approves it in
   Routines and lets it run once (Test in the editor first).
3. Running needs Bob's tool runner, which the Rust brain doesn't have yet (brain/PORT.md "routines").

## What failed or was left out

- Nothing failing. Left out on purpose: `make_chart` (its routine field `path` doesn't match the tool's `file`
  argument in Bob's runner) and `file_hands` move/copy (the routine fields don't reach the tool's `paths`). Only
  `tidy` with `folder` is used. Worth fixing in the brain port: routine tool fields should match tool arguments.
- No send-email routine: Bob has no tool for it, and sending something outside the computer needs a person's OK.
