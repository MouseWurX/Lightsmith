# Handoff: README front page look

Code map: [README.md](../../README.md), [docs/brand/MAP.md](../brand/MAP.md), [docs/MAP.md](../MAP.md).

## What changed (23 Dec 2026)

- README header: the Lightsmith logo at 72 px, the name, a one-line tagline, a badge row (download preview, docs,
  models on Hugging Face, build status, GPL-3.0) and a short contents line, after the WickTrim README's look.
- Headings are written as visitor questions ("What does it do?", "How do I install it?" and so on).
- New "What else do you make?" row: Lightsmith, Lamplight, WickTrim and Bob tiles, same size, each linked to its repo.
- Logos are copied into `docs/brand/` from MouseWurX/lamplight (`lamplight/brand/`, branch lamplight), not linked.
- Stale folder paths in the README fixed for the four-folder layout.

## How it was checked

Rendered with GitHub's Markdown stylesheet in a headless browser (pictures in the PR). The badges come from
img.shields.io, which the cloud box cannot reach, so the picture uses look-alike badges; the real ones show on GitHub.

## Next step

Owner looks at the PR picture, then merges. Nothing else open.

## What failed

The Hugging Face model card page could not be opened from the cloud (blocked), so the look follows the WickTrim
GitHub README instead.
