# Harness and computer routes in the Rust brain (slice 10)

Part of the Rust-brain-only push (Dec 21, 2026). Ports Bob 4ac3ae6's harness and This computer write routes.

## Code map

- `crates/brain/src/harness_routes.rs`: group "harness" (harness-routes.js with harness.js, crash-catch.js, quiet-hours.js,
  chat-places.js, weekly.js, guest-chat.js).
- `crates/brain/src/computer_routes.rs`: groups "everyday-writes" and "backup-writes" (everyday-routes.js, profiles.js,
  checkins.js CheckIns.change, server.js /api/users/switch and /api/backup*).
- `crates/brain/src/lib.rs`: route rows after the everyday rows; `start_groups` writes the run marker, `stop` ends it.
- `crates/brain/src/everyday.rs`: GET /api/everyday/focus now reads the focus timer; `load_sheet` shared.
- Parity homes `harness`, `harness-streak`, `computer-writes` (crates/brain/tests/homes, cases.json, golden).

## Where it stands

Ported and parity-tested against Bob 4ac3ae6 (every answer and file change in the three homes matches):

- GET/POST /api/harness, /api/harness/show, /api/harness/clear (undo, weekly, places, crashes)
- GET /api/crash, /api/crash/report, POST /api/crash (seen, remove, Safe start go, back, no)
- GET /api/quiet, POST /api/guest
- POST /api/everyday/spending, /seen, /focus, /profiles (owner's add, rename, remove; the refusals)
- POST /api/users/switch (to the owner), POST /api/checkins (settings), POST /api/backup, /api/backup/restart

Already in Rust before: GET /api/weekly, POST /api/settings-undo.

Deliberate difference: "key" is a secret field name, so cfg leaves globalAsk.key out; harness_routes.rs `full_cfg`
puts the saved shortcut back (opened with the locked box if sealed), as Node holds it.

## Not ported (plain 501 naming it, nothing changed)

- Switching to another person: every read would have to follow their folder (chats, memory, keys). Rust answers only
  while no people are set up, so the owner is always in.
- Removing a person who saved an e-mail password (needs the key store's write).
- Run a check-in now (its checks and the small brain).
- Backup browse, save, pick, now, restore: the window's folder and file pickers, and backup.js makeBackup,
  readBackup, stageRestore (zip writing, scrypt-locked keys, staged restore).

## Next step

1. Port backup.js makeBackup/readBackup/stageRestore (zip.rs has write_zip; crypto.rs has scrypt and AES-GCM).
2. Wire the focus timer into the chat desk: hold check-ins, reminders, tidy notes and Lab results while it runs, and
   post the "Focus done" summary (everyday.js Focus.hold, finish, focusSummary).
3. Guest chats: POST /api/guest {end} should let the desk drop that chat from memory when the desk keeps guest chats.

## Tests

- `cargo test --release -p lightsmith-brain --lib -- harness_routes computer_routes` (unit tests)
- `cargo test --release -p lightsmith-brain --test parity` (homes harness, harness-streak, computer-writes)
- Re-record: `BOB_APP=<bob 4ac3ae6>/app LIGHTSMITH_RECORD=1 LIGHTSMITH_ONLY=harness,harness-streak,computer-writes
  cargo test --release -p lightsmith-brain --test parity`, then put tests/golden/BOB-COMMIT.txt back (a `git archive`
  checkout reads as "unknown").

Not yet checked in the app.
