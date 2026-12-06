# Handoff: MTP for Qwen 4

Branch `claude/project-thread-yvgdpp`, stacked on the GUPPI branch (`claude/project-thread-0udbej`, PR 31) because
both change `engine/args.rs` and this uses GUPPI's `Built.notes`.

## Where it stands

- Cause found: `args.rs` built the everyday MTP args only when the Conductor had not planned the load
  (`cpu || cond.chat > 0`). Ported unchanged from Bob's `src/llamacpp.js` on 2026-12-02 (commit 3330a6e), no reason
  recorded. The Conductor is the default from Lamplight 43, so Qwen 4 never used its MTP head. Not engine work:
  Lamplight already takes `--spec-type draft-mtp`.
- Fixed: MTP runs with the Conductor. Any load where the model has an MTP head but runs without it gets a note
  saying why (`extras::mtp_note`). A file whose MTP layers were cut in conversion gets its own note.
- Tests: `brain/tests/mtp_args.rs` (fails if the Conductor drops MTP again, or if MTP goes off with no named reason);
  `engine_args.rs` parity cases that now differ from Bob are marked `unlikeBob`.
- npc model files (header check, Dec 6): every Qwen 4 35B-A3B file there (qwen4exp, 41 blocks, 256 experts) has
  `nextn_predict_layers = 1` and its MTP tensors in blk.40, so the head is built in; no separate MTP file is needed.
  The engine there (Lamplight build 12359) carries `qwen4exp` and `draft-mtp`. Not yet proven by a real load.
- Speed on npc: not measured yet. The GPU lock was held by the GUPPI bench; the A/B (no MTP, then 1, 2, 3 guesses)
  runs after it.

## Next

1. The owner reviews (launcher change) and checks it in the real app on npc with Qwen 4.
2. Show `Built.notes` in the chat (same open work as GUPPI's notes, docs/guppi.md).
3. If npc numbers show 1 vs 2 guesses differ from `table_guesses`, retune it there.

## Code map locations

- `brain/src/engine/MAP.md`: `args.rs` (speculative decoding section), `extras.rs` (`mtp_args`, `mtp_note`,
  `everyday_turbo_args`, `table_guesses`), `gguf.rs` (`Info.mtp`, `mtp_in_header`).
- Tests: `brain/tests/mtp_args.rs`, `brain/tests/engine_args.rs`, `brain/tests/engine/cases.json`.
- Docs: `docs/decisions.md` (2026-12-06 MTP entry), `docs/guppi.md` (MTP row).
