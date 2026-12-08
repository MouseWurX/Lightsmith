# Handoff: README rewrite with speed tables

## Where it stands

- `README.md` rewritten: what Lightsmith does today, install from the preview pre-releases, speed tables, how the
  parts fit, build, documentation and code map links, contributing, credits and licence (kept from the old README).
- Speed tables use only numbers already recorded in this repository. Today that is one partial reading: Qwen 4
  35B-A3B UD-Q4_K_XL on the RTX 5070 Ti 16 GB, Lamplight next50 (build 12614), MTP off, 22 s load, 15.1 GB graphics
  memory, "about 46 tok/s on the first prompt", stopped by the 3 GB free-RAM guard (6 Dec 2026, from PR 43's
  `docs/handoffs/mtp.md`). Every other row reads "not measured yet".
- Searched for other measured numbers: open and merged pull request bodies and comments (#43, #77, #96, #98, #99,
  #73), `docs/`, every `MAP.md`. PR 98 (reply speed readout) and PR 99 (steady prompt, `prompt-bench`) have no
  seconds or tokens a second measured on a real card yet.

## Next

1. When a run fills a row (Qwen 4 IQ4_XS on Lamplight 49 with MTP off and 1, 2, 3 guesses; `prompt-bench` off and
   on; a 6 GB laptop model), replace "not measured yet" with the number, the date and a link to where it is recorded.
   Keep model file, quantization, card, engine release and date on every row.
2. The README's "How these numbers are taken" describes the chat speed readout from PR 98. If PR 98 does not merge,
   remove that bullet.
3. The root `CODEMAP.md` is in open PR 29 (parity thread) and not on `main` yet, so the README links each `MAP.md`
   directly. When PR 29 merges, add a link to `CODEMAP.md` in the README's Code map section.

## Code map locations

- `README.md` (root; no `MAP.md` covers it). Its Code map section lists every `MAP.md` on `main` as of this change.
