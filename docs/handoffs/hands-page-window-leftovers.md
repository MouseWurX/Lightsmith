# Hands page and window leftovers in the Rust brain

Ported from Bob 4ac3ae6 (`app/src/hands-routes.js`, `more-tools-routes.js`, `more-tools.js`, `pick-folder.js`,
`server.js`) and Bob main's `look-colours.js` (newer than 4ac3ae6). These are routes the window already calls that no
slice owned (rust-only/window-calls-missing.md, Dec 21). Branch `claude/project-thread-4z8z9n`.

## Code map locations

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `hands_routes.rs`, `window_routes.rs`, `more_tools.rs`; hands.rs `view`
  (the `running` list and each connected app's `running` are real now).
- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): hands_run.rs `running_now`, `stop_run`; mcp_hand.rs
  `check_server`; files_hand.rs `undo_job`.
- [crates/brain/tests/MAP.md](../../crates/brain/tests/MAP.md): the `hands-clicks` parity home.
- Route table: crates/brain/src/lib.rs `ROUTES` (groups `hands`, `settings`, `settings-writes`, `models`).

## Where it stands

Done, tests pass (28 unit tests in the new and touched modules; parity home `hands-clicks`, 29 calls recorded live
against Bob 4ac3ae6, answers and the files each call writes match):

- POST /api/hands/settings: master switch, each Hand, hard limits, time limit, sort rules, eyes check, strict offline,
  and the folders ticked for chat (pasted paths cleaned; a path that isn't a folder comes back in `refused`).
- POST /api/hands/stop: stops one running command by its run id, from anywhere the window is open. Every Run Hand
  command is now listed while it runs (hands_run.rs), which also fills the Hands view's `running`.
- POST /api/hands/undo: undoes one file job (the click is the OK, no Hand needs to be on), with `done`, `failed`,
  `manual` as Bob answers.
- POST /api/hands/recipes and /run-recipe: save (checked as the Run Hand checks a command), remove, run now; the run's
  live output goes to the window as the chat's run events, each with the recipe's name.
- POST /api/hands/mcp: add, paste a setup from another app, switch, remove, Check. New apps come in switched off. An
  app's environment values are sealed in the locked box (lockSecrets, on by default); when the box isn't open the save
  is refused rather than writing a key down plain.
- GET /api/look: Lightsmith's own theme (Dark, Light, the two high-contrast ones, custom themes) for the cube and
  Quick view, with Bob's theme ids read as the nearest of ours. System answers Dark (the brain can't see the
  computer's preference; the window can).
- GET /api/downloads: the model shop's list.
- More tools saves the email app password, a private calendar link and a service key through `Brain::save_key` (the
  Safety slice's locked-store writer), in Bob's order and logbook words; removing a calendar, a service or the password
  takes its key away. With locked secrets on and no box that opens, the save is refused in words and nothing is written.
- POST /api/pick-folder: Windows' folder picker on top of the window, the Mac's "choose folder", zenity or kdialog.
- GET and POST /api/more-tools: switches, email account details, calendars from a file, web services, page watches,
  watch hours, the email test, and what is ready here (Python, packages, word list, FFmpeg, picture reader, hearing).

Not ported, on purpose:

- GET /api/themes and POST /api/keys: neither is in Bob, and the shipped Settings catalogue (crates/pages/settings/routes.json)
  calls neither; they appear only in a unit-test fixture in pages/settings/src/routes.rs. Nothing to answer.

Deliberate differences from Bob (parity `ignore` in crates/brain/tests/cases.json says why):

- Notes and switch labels name Lightsmith, not Bob ("Let Lightsmith use a calculator").
- Refusals from another device say "this computer", not Bob's "replicant matrix".

## Next step

- More tools parts that answer plainly that they aren't here yet:
  - the calendar Test button;
  - Get Python and Get packages (the one-time downloads). The word list is ported (missing-chat-tools.md).
- POST /api/hands/quick, /browser, /selftest, /pwned are still Node's; the window doesn't call them today.
- Not yet checked in the app: save an email app password, a calendar link and a service key in More tools, then
  read mail and a calendar from chat. Press Browse in Settings, Projects on Windows, Mac and Linux, and tick a folder on the
  Hands page, then use it from chat.

## What failed

Nothing open. The first parity run showed the Blender preset (left out on purpose, as for GET /api/hands) and five
newer package names in More tools; both fixed.
