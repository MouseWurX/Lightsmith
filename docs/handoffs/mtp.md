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
  Lamplight a note says to update the engine. PR 43 was stacked on #31 and merged into #31's branch on Dec 8; the MTP part went to main on its own (this PR) so it ships without waiting for GUPPI.
- Speed A/B on Lamplight 49, npc, Dec 7 10:39 PM Edmonton (npc job queue, 4.2 min, exit 0). Qwen 4 35B-A3B
  Uncensored IQ4_XS (28.8 GB, about 15.5 GB on the card, the rest in RAM), 64K context, q8 cache, 300 tokens per
  prompt, tokens a second:

  | Setup | csv | fridge | story | mean | vs off | drafts kept |
  |---|---|---|---|---|---|---|
  | MTP off | 19.66 | 40.14 | 56.72 | 38.84 | 1.00x | - |
  | MTP, 1 guess | 21.24 | 43.70 | 57.25 | 40.73 | 1.05x | 394/502 (78%) |
  | MTP, 2 guesses | 23.37 | 42.99 | 53.38 | 39.91 | 1.03x | 490/809 (61%) |
  | MTP, 3 guesses | 21.62 | 40.28 | 50.60 | 37.50 | 0.97x | 500/1182 (42%) |

  One guess is best on this spilled load. Gain is small (5%) because the spilled experts, not the writing steps, set the pace. No errors, RAM
  guard never tripped (lowest free RAM 3.3 GB), peak VRAM 15.6 GB. Open question: the words written differed from
  MTP off on all three prompts in every MTP setup; speculative decoding should give the same words when sampling
  is greedy, so either the test sampled with temperature or Lamplight's MTP path changes the output. Not yet
  checked which; worth a Lamplight question if the test was greedy.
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

1. Done: Lamplight 49 shipped the fix; A/B on npc done (above). Check whether the test sampled greedily, to settle
   the different-words question.
2. The owner reviews (launcher change) and checks it in the real app on npc.
3. Show `Built.notes` in the chat (same open work as GUPPI's notes, docs/guppi.md).
4. Done Dec 8: Qwen 4 guesses 3 words with Qwen's new MTP head, 1 with the old or an unknown head, plus a note
   (`extras::qwen4_guesses`, `qwen4_head_note`; fingerprint `gguf::Info.mtp_head`, Lamplight's mtp-head-id method:
   one sha256 over full tensor name then F32 bytes of nextn.enorm, nextn.hnorm, attn_q_norm, attn_k_norm on the head
   layer; old c0bc38e9c8a1289b, new 80aa6346046b3bbc). npc check: both 35B files there (Uncensored IQ4_XS and the
   tq2s split) have the OLD head, so the npc A/B measured the old head.
5. Next: the owner downloads a Qwen 4 file with the new head (Unsloth, 7 Dec on) and re-runs the A/B on npc.

## Code map locations

- `brain/src/engine/MAP.md` (arrives with PR 31; until then `brain/src/MAP.md` engine section): `args.rs` (speculative decoding section), `extras.rs` (`mtp_args`, `mtp_note`, `mtp_engine_ready`, `QWEN4_MTP_FROM_BUILD`,
  `everyday_turbo_args`, `qwen4_guesses`, `qwen4_head_note`), `gguf.rs` (`Info.mtp`, `mtp_in_header`, `mtp_head`).
- Tests: `brain/tests/mtp_args.rs`, `brain/tests/engine_args.rs`, `brain/tests/engine/cases.json`.
- Docs: `docs/decisions.md` (2026-12-06 MTP entry), `docs/guppi.md` (MTP row).
