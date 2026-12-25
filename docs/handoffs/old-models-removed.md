# Handoff: three old models removed

The Hugging Face pages of Bobert 35Bob, Riker 28Bob and Bill 20Bob were deleted on 24 Dec 2026 (owner, by way of
Models), adapters included, so the three can't be rebuilt from there. The Flash-Next
cuts (Bobert 101Bob, Riker 89Bob, Bill 77Bob) stay.

## Where it stands

- `crates/brain/data/catalog.json`: the six entries (Q3_K_M and Q4_K_M of each) are out. An online list never removes a
  built-in entry, so they had to leave here too. `updated` is unchanged on purpose: Bob's list dated 24 Dec must stay
  newer than ours, or it would be ignored. Compared with Bob's list after his PR 528: every entry of his is here and the
  same, but for our wording on Qwen 4 35B-A3B and a Bob-only version note; ours has 14 more of its own.
- Forge plans, which would otherwise rent a card and then fail to download:
  - `bench-bobert.json` serves stock Qwen3.6-35B-A3B. The Lab's Open a rental takes its card list from it, by that name.
  - `gptoss-lessons-v5.json` has no Riker step.
  - `riker-calib.json` keeps only stock Qwen3.6's check. Open a rental takes its Brain Engine build from it.
  - `bill-v3.json` (made Bill from Bobert, then tested all three) and `publish-bill.json` (rebuilt Bill and uploaded him)
    are deleted. They are in git history.
- `forge/forge/README.md` and the comments in `pod/run.sh` no longer give the pages as examples.
- Test: `catalog.rs` `nothing_downloads_from_the_removed_pages`. The Bobert address in the console's tests is sample text.

## Next

- Not checked in the app: the Models page without the six, and Open a rental's list of models. No rental was run.
- Someone who installed one of the six keeps the file; it no longer has a catalogue entry.
- A list saved from Bob before his PR 528 merged can still show the six until the next catalogue check.

## Code map locations

`crates/brain/src/MAP.md` (catalog.rs), `forge/MAP.md` (`forge/plans/`).
