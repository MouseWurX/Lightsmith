# Handoff: files, folders and models between Mesh devices

Bob's "Files and brains" (bob-net-files.js, net-files-routes.js, public/net-files.js at 4ac3ae6) in the Rust brain and
the window. A person picks a file, a folder or a model and one of their devices; someone presses Accept there; that
device then copies it, checks it and can stop and resume. The switch is Send files and models (`netFiles`), off until
turned on, on both devices, because it sends data out (docs/default-on.md).

## Code map locations

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), section "Mesh": `mesh_link.rs` (calling another device), `mesh_links.rs`
  (Wi-Fi, cable, USB4), `mesh_files.rs` (sending and receiving), tests in `mesh_files/tests.rs`.
- [crates/ui/src/MAP.md](../../crates/ui/src/MAP.md): `mesh_files.rs` (the cards over every page, the Files between devices panel).
- [crates/app/MAP.md](../../crates/app/MAP.md): `App::mesh_cards`. [crates/pages/settings/MAP.md](../../crates/pages/settings/MAP.md): `Panel`.
- [crates/brain/PORT.md](../../crates/brain/PORT.md): row "bob-net: files". Help topic `mesh-files` in `crates/ui/help.md`.

## How it works

1. The sender offers names and sizes, with a one-time token (POST /api/bob-net/files/offer, or offer-folder).
2. The receiver shows a card. Nothing is written before Accept; an offer lasts 10 minutes there, 3 days at the sender.
3. The receiver pulls pieces of up to 256 MB (GET files/get) into `name.part`, retries a dropped line 12 times, then
   pauses. Resume, also after a restart, goes on from the part.
4. It compares the SHA-256 with the sender's (GET files/hash) and only then gives the file its name.
5. It tells the sender how it went (POST files/said); Stop sending takes the offer back (POST files/stop).

Paths, fields, event names and the two saved lists are Bob's, so Lightsmith and Bob send to each other.

Different from Bob on purpose: a finished file in a stopped folder isn't copied again; a model split in parts goes with
all of them; a full or failing drive says so instead of "lost the line"; the sending window hears when a copy ends
(`net-file-out`); a folder typed into the path field is sent as a folder; files land in "From other devices".

## Where it stands

Tested in the cloud:

- 13 tests with two made-up devices (accept, decline, lost offer, dropped line, restart and resume, changed copy, no
  room, Gaming, stop from both sides, folder, model with card and picture reader, split model, who may call what).
- Two real bob-core programs over HTTP with sign-in: 700 MB, stopped, resumed, and the copy identical.
- Lightsmith to Bob 4ac3ae6 and Bob to Lightsmith: a file, a folder and a .gguf each way, all identical.
- The full verify command on Linux: one Help wording test failed, was fixed, and what the fix touches passed again.
- Pictures: `lightsmith-shot` writes `panel-mesh-files.png` and `mesh-file-cards.png`.

SHA-256 (`hash.rs`) is now ring's, which uses the processor's own instructions; every other user of it gains too.
Windows reads a drive's free room now (`host.rs` `disk_free`, GetDiskFreeSpaceEx), needed for the 10 GB floor.

Not yet checked in the app: no person has sent a file between two real devices. Speed on real Wi-Fi, cable and USB4
links, and the drive reading on a real Windows computer, are unproven in our lab, as we have yet to test.

## Next step

Check it in the app on two devices once the Mesh stack lands: pair, turn the switch on in both, send a file, a folder
and a model, stop one half-way and resume it.

## What failed

- Two programs on one computer see each other's calls as coming from their own address, so in such a test the caller
  is known by name only: the device list must hold the exact name the other sends (`windowsName`).
