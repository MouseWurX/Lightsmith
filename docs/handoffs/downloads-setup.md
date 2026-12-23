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

## Different from Bob on purpose

- Bob leaves downloads waiting after a restart until something else starts one; here they carry on.
- Links in Hugging Face's cache have relative targets. Bob links the link, which breaks; here the file itself is linked.

## Next step

Not yet checked in the app. A person should install and remove a program, press Find on my drives, and restart with
a download waiting.

Unproven in our lab, as we have yet to test: the drive search on real Windows and Mac drives (with and without
Everything), hard links across drives, engine installs from the Programs tab, and the 20 added models running.
