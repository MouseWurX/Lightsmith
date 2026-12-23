# Handoff: Mesh settings in the Rust brain (slice 15, first part)

Mesh is Lightsmith's name for Bob's Bob-Net (Squeak, Dec 21): "Mesh" on every screen, "P2P Local Mesh" only as
the one-line description in Settings. The API paths (/api/share-brains,
/api/bob-net/*, /api/lend/*), the config.json keys (`share.*`) and the link log's file name stay as Bob has them, so
existing settings load unchanged.

Slice 15 of the Rust-brain-only plan: Mesh, sharing and lending. Lowest priority, so the parts the app uses come
first. Lightsmith's window calls only GET and POST /api/share-brains (Settings, Devices: every `share.*` row in
`crates/pages/settings/routes.json`). Those are ported, with the reads that need no other device.

## Code map locations

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `mesh.rs` (section "Mesh settings").
- `crates/brain/src/lib.rs` `ROUTES`: group `mesh`.
- [crates/brain/PORT.md](../../crates/brain/PORT.md): rows "mesh" and "bob-net: writes".
- [crates/brain/tests/MAP.md](../../crates/brain/tests/MAP.md): `parity.rs`, home `tests/homes/mesh`, answers
  `tests/golden/mesh.json`.

## Where it stands

Ported from Bob 4ac3ae6 (share-brains.js shareView, cleanSharePatch, saveShare; job-pick.js cleanJobPick;
link-log.js tailLinkLog; share-card.js address helpers; server.js routes):

| Route | Notes |
|---|---|
| GET /api/share-brains | The view. A passcode never leaves: only `passcodeSet`. `lenders` lists each usable device with no hello yet (`ok: null`); `introductions` is empty |
| POST /api/share-brains | Every switch, mode, speed cap, spread, when, task pick, add, remove and reorder, with Bob's refusals and logbook lines |
| GET /api/share-brains/link-log | Both halves of bob-net-link.log, `lines` 1 to 500 (120 by default) |
| GET /api/bob-net/carry-out | The devices a chat can go to, and Receive chats |
| GET /api/bob-net/pair | No pairings under way (`{}`) |
| GET /api/lend/powers | No card lent (`powers: null`) |

Tested: 7 unit tests in `mesh.rs` (addresses, reading the home networks from `ip`, `ifconfig` and PowerShell,
the view, the task pick, every refusal, passcode locking, the link log), and the parity home `mesh` (25 calls)
recorded against Bob 4ac3ae6's own brain: every answer, config.json and logbook line match.

Keys: passcodes stay locked as they are in config.json. A new one is locked with the box before it is written; a box
that won't open refuses the write. Deliberate difference from Node: Node opens every secret and locks them again, and
with a stuck box writes the ones it couldn't open as empty, losing them. Rust keeps them.

Not in the app yet: group `mesh` is a cut-over group, not in `crates/app/src/host.rs` `RUST_GROUPS`. The switch-over
(slice 17) turns it on with the rest.

Not checked in the app: no person has used Settings, Devices on the Rust brain yet.

## Next step

Screens: done in the follow-up PR. Settings shows the section as Mesh, with "P2P Local Mesh: your phone and your
other computers running Lightsmith, linked over Tailscale or your home network." under its title; the rows that
name the network read Mesh access, Mesh devices, Mesh mode and Introduce Mesh devices (crates/ui/src/screens.rs
`section_description`, crates/ui/settings-catalog.json). Section id and setting keys stay `devices` and `share.*`.

Since then: pairing and hellos ([mesh-pair-lend.md](mesh-pair-lend.md)), sharing a card, whole tasks, Check links and
the Wi-Fi band ([mesh-cards-jobs.md](mesh-cards-jobs.md)), files and models (mesh-files.md). Still to port: carry
(/bob-net/carry, POST carry-out), approval cards on every device, introductions, /bob-net/party and /net-overlay.

## What failed

- First parity run: Node didn't start, because a home with the device door switched on (`remote.enabled`) prints a
  different first line. The home keeps the door off; the unit tests cover an open door.
- Repeated GET calls in one home must differ (a query such as `?after=writes`), since answers are kept by call.
- Reading `share` from the settings view (`Brain::cfg`) gave stale answers: it leaves secrets out and drops a speed cap
  a newer default replaced. `share` is read from config.json each time.
