# Handoff: a deleted model file no longer hides another copy

Asked for by Models (handoffs issue 173): what happens when a model file is deleted by hand, before the next scan?
Nothing crashed and a missing file was never picked, but two leftovers hid another copy.

## Places in the code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `models.rs` `locate`, `model_find.rs` `name_free`, `link_files`,
  `link_missing_parts`.

## What changed

- `locate` took the first file of the right name in model-scan.json and only then looked whether it exists. It now takes
  the first that exists.
- A symbolic link in the models folder's `found/` whose file was deleted kept its name for good, so another file of that
  name was never linked. The next look takes such a link away when it needs the name. Only links are removed, never files.

A link to a drive that is unplugged looks the same as a dead one. It is replaced only when another file of the same name
is found, and the first file is then reported as sharing its name until that one is gone.

## Where it stands

Unit tests cover both, on Linux; the symbolic link test runs on Mac and Linux only. Not yet checked in the app.

## Next step

Nothing planned.
