# Handoff: planners that skipped tests (25 Dec 2026)

Branch `claude/project-thread-7j9aez`. The owner, 25 Dec 2026: no program that skipped a step may stay.

## What this pull request changes

Removed from `forge/forge/pod`: `bits-pilot.sh`, `part_bits.py`, `mixed_bits.py`, `word_bands.py` and `bits_pick.py`. They picked a type for
each part of a model from a calculated estimate, without testing each part alone at each size. Nothing in the app, the Forge or the
tests called them.

## What stays

- Bits by part in Make a brain ("fit a size"): llama-quantize's own `--target-size`, not our planner. The app shows it as an option.
- The WickTrim card: it refuses to start, because its recipe isn't in. When it comes, it must run the WickTrim program
  (MouseWurX/WickTrim), which refuses to plan or round before every part is tested alone at every size and the plan has
  beaten the rivals' files.
- `heal_scales.py`: it changes only scales in a finished file and plans nothing.

## Code map

- [forge/MAP.md](../../forge/MAP.md): the Forge's scripts.

## Left

Nothing. No screen changed, so there is nothing to check in the app.

The parity test failed on this pull request for a reason of its own: Bob's check-ins on weekdays come next on Monday when
the test runs on a Friday or a weekend, and the test only knew times within a day of now. `next_weekday` in
`crates/brain/tests/parity.rs` allows a weekday up to three days ahead. Any branch built on such a day needs it.
