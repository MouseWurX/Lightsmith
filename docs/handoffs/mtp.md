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
- Speed on npc (Dec 6, lock held): no MTP numbers, because Lamplight up to 48 crashed on Qwen 4's MTP head (below).
- Dec 8: Lamplight 49 carries the fix (patch 0300) and is Lightsmith's pinned engine (PR 77, merged). Qwen 4 uses
  MTP from Lamplight 49 on (`extras::QWEN4_MTP_FROM_BUILD = Some(49)`, Lamplight's own release number); on an older
  Lamplight a note says to update the engine. This branch now carries #31 refreshed with main (1cc576b), and main's PR 77; full verify passes.
- Speed A/B on Lamplight 49 (uncensored IQ4_XS, the Q4_K_XL was removed): queued in the npc job queue, waiting for
  the queue to resume. Results go in this file and the PR. Dec 8: the first queue entry asked for 20 GB RAM, which
  npc (about 18 GB available, 3 GB floor) never has, so it is being re-queued with at most 15 GB; the 3 GB free-RAM
  guard still stops a run that spills further.
- The engine Lightsmith and Bob install today (brain-engine-46b12359, build 12359) can't load Qwen 4 at all:
  "unknown pre-tokenizer type: 'qwen4'". next50 (build 12614) loads it.
- Partial baseline on next50, no MTP, Bob's line: loaded in 22 s, 15.1 GB VRAM, about 46 tok/s on the first prompt;
  then free RAM fell from 22.6 GB to 3.0 GB and the 3 GB guard stopped it. A fair baseline also needs Bob's later
  Qwen 4 settings (`--moe-cache-mib 8000 --moe-cache-cpu-share 0`).

## Lamplight request: Qwen 4 MTP crashes

For [MouseWurX/lamplight](https://github.com/MouseWurX/lamplight), under its own rules. Not worked around here.

- Model: Qwen4-35B-A3B UD-Q4_K_XL (2 parts), `general.architecture = qwen4exp`, `qwen4exp.nextn_predict_layers = 1`,
  head tensors in blk.40: `nextn.eh_proj`, `nextn.enorm`, `nextn.hnorm`, `nextn.hc_head_down`, `nextn.hc_head_up`,
  `nextn.hc_head_norm`.
- Builds: next50 (12614, commit 8465b72d3) and next56 (12617). Windows 11, RTX 5070 Ti 16 GB, 32 GB RAM.
- Command: `llama-server -m <part 1> --fit on --fit-target 600 -fa on --jinja --load-mode mmap --lazy-mode on
  -ctk q8_0 -ctv q8_0 -np 1 -c 65536 --spec-type draft-mtp --spec-draft-n-max N` (N = 1, 2, 3).
- With `--fit on`: the process exits during the fit step, right after "getting device memory data", with no error
  line. The same command without `--spec-type draft-mtp` loads and serves.
- With `--fit off -ngl 99 --n-cpu-moe 28` and n-max 2: the model loads to 100%, then the process dies with an access
  violation (0xC0000005).
- Wanted: `draft-mtp` works on qwen4exp (the head's `hc_head_*` tensors look new compared with Qwen 3.5's), and the
  fit step counts the MTP head's memory. Tell Lightsmith the first fixed build so `QWEN4_MTP_FROM_BUILD` can be set.
- Also for the kit: build 12359 (the engine installed today) can't load Qwen 4 (unknown pre-tokenizer `qwen4`).

## Next

1. Done: the Lamplight request was handed over and 49 shipped the fix. Next is the A/B on npc (no MTP, then 1, 2, 3
   guesses, 3 GB free-RAM guard with mmap on, as the owner approved).
2. The owner reviews (launcher change) and checks it in the real app on npc.
3. Show `Built.notes` in the chat (same open work as GUPPI's notes, docs/guppi.md).
4. If npc numbers show 1 vs 2 guesses differ from `table_guesses`, retune it there.

## Code map locations

- `brain/src/engine/MAP.md`: `args.rs` (speculative decoding section), `extras.rs` (`mtp_args`, `mtp_note`, `mtp_engine_ready`, `QWEN4_MTP_FROM_BUILD`,
  `everyday_turbo_args`, `table_guesses`), `gguf.rs` (`Info.mtp`, `mtp_in_header`).
- Tests: `brain/tests/mtp_args.rs`, `brain/tests/engine_args.rs`, `brain/tests/engine/cases.json`.
- Docs: `docs/decisions.md` (2026-12-06 MTP entry), `docs/guppi.md` (MTP row).
