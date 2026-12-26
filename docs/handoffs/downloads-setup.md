# Handoff: downloads and setup

Group 5 of the Bob parity gaps (Dec 22): engine downloads, pulls through Ollama, downloads into other folders, and
Set it up cards with one of those.

## Places in the code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), section "Downloads and setup".
- [crates/pages/models/MAP.md](../../crates/pages/models/MAP.md): the Programs tab, Find on my drives.
- `crates/brain/PORT.md`, the downloads notes.

## Where it stands

- Engine installs, Ollama pulls and ACE-Step's folder were already ported; the gap list was out of date there. The
  unused 501 refusals are gone from the shop, the download route and the Set it up card.
- Models already on the computer (other apps' folders, any drive) are found and linked into the models folder.
  Nothing is copied, moved or deleted. It runs once by itself after the first start, then on a button.
- At start: waiting downloads carry on (when "Resume downloads at startup" is on), the folders are scanned, and the
  model list is checked once a day.
- 20 catalogue entries Bob gained after the recorded answers were added to `crates/brain/data/catalog.json`. `parity.rs`
  leaves them out of the comparison (`NEWER_THAN_RECORDED`).
- An entry with `notYet` is listed with its reason and can't be downloaded.
- Models page: a Programs tab (install, get newest, finish an update, go back, remove), Find on my drives and Rescan
  folders under On this computer.

- First-run setup (Dec 23, after the first real run offered a 29 GB download of a model that was already there): it
  runs the drive search first, puts models on this computer at the top (also files the catalog doesn't know), counts
  only what is missing, copies in a Lamplight found in another home, and has "Skip setup and download nothing" on every
  card. The hardware card reads the graphics card's name from `gpu.name`.
- On the real PC (Dec 23) setup finished with a local model and downloaded nothing. Two Qwen 4 builds stayed
  "partial": they share their second part (one file, a name in each folder) and only one name was linked. Every name
  of a split model's part is linked now, and a look kept by an older version is run again at start (`LOOK`).
  That did not help when the shared part is on the computer under one name only, which is the case on the real PC
  (Dec 23). After a look, a catalogue model's missing part is now also searched for by size and SHA-256 and linked
  under its own name (`link_missing_parts`). Not yet checked in the app.
- A Lamplight from another home is used only when it is at least the pinned version; an older one is updated by the
  engine keeper at the next start.
- The note of where the home folder is goes in appData/Lightsmith, no longer in Bob's folder (still read from there).

- Fixes from the first model file added on the real PC (Dec 24):
  - Copy and paste reach other apps. The window's backend leaves out the clipboard, so `crates/app/Cargo.toml` turns
    egui-winit's `clipboard` feature on. Before that, text copied elsewhere could not be pasted anywhere in the window.
  - Make default works for a file you added (`model_writes.rs` `use_model`), and a converter's leftover name such as
    "hf 256x23B" gives way to the file's name (`models.rs` `says_nothing`).
  - File pickers belong to the window on Windows (`crates/ui/src/dialog.rs`), so they can't open behind it. That is the
    likely reason Add a model file did nothing there; not confirmed on that PC.
  - The model, role and hardware lists are read beside the front door (`core/src/routes.rs` `SLOW_LISTS`), so other
    requests go on meanwhile.
  - Copy, paste, Make default and the Roles list were tried in the running app on Linux (debug build, no real model).

## Different from Bob on purpose

- Bob leaves downloads waiting after a restart until something else starts one; here they carry on.
- Links in Hugging Face's cache have relative targets. Bob links the link, which breaks; here the file itself is linked.

## Next step

Not yet checked in the app. A person should install and remove a program, press Find on my drives, and restart with
a download waiting.

Unproven in our lab, as we have yet to test: the drive search on a Mac and with Everything (it ran on a real
Windows PC on Dec 23: 138 files in 3 minutes, 94 linked), hard links across drives, engine installs from the Programs tab, and the 20 added models running.
