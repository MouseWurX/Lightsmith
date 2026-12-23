# Handoff: GSQ-RCO models and their uncensored versions

Branch `claude/project-thread-6rklwh`. Asked for on 8 Dec 2026: the seven ISTA-DASLab GSQ-RCO GGUF releases, plus
heretic or uncensored versions of each.

## Code map locations

- `crates/brain/data/catalog.json`: the 14 new entries (ids below), appended at the end of `models`.
- `crates/brain/src/catalog.rs`, `crates/brain/src/config.rs` (`save_name_of`): how `saveAs` and `gguf-part-N` files are read.
- `crates/brain/src/model_safety.rs`: blocked uploaders and the template check that runs before the engine loads a file.
- `crates/brain/src/engine/args.rs`: the only Lamplight launcher; it passes the first shard and llama.cpp opens the rest by
  name from the same folder.

## What was added

One recommended file per model, chosen for speed first and fit on npc (16 GB card, 32 GB RAM) second. All files are
pinned to the commit seen on 8 Dec 2026 with bytes and sha256 from Hugging Face. Every entry is `trial: true`.

| Id | File | Download | On the card | npc | Laptop (6 GB) |
|---|---|---|---|---|---|
| `inkling-2-mini-gsq` | IQ3_S | 11.4 GB | about 10.5 GB | fits whole | experts in RAM (IQ2_S would suit it better) |
| `inkling-2-mini-gsq-uncensored` (Abiray, Unbound v3.1) | IQ3_S | 11.6 GB | about 10.7 GB | fits whole | experts in RAM |
| `qwen3.8-27b-gsq` | IQ3_S with MTP | 12.1 GB | 12.1 GB | fits whole | dense 27B, mostly in RAM: slow |
| `qwen3.8-27b-gsq-heretic` (0bserverx) | IQ3_S with MTP | 12.2 GB | 12.2 GB | fits whole | slow |
| `qwen4-35b-a3b-gsq` | IQ3_XXS + n-gram Q8_0 | 37.3 GB | 14.0 GB | fits | experts in RAM |
| `qwen4-35b-a3b-gsq-abliterated` (SC117) | IQ3_XXS + ISTA n-gram Q8_0 | 37.3 GB | 14.0 GB | fits | experts in RAM |
| `qwen3.8-flash-next-coder-gsq` | IQ1_M (half the experts) | 58.4 GB | 29.6 GB must be in memory | part in RAM | no |
| `qwen3.8-flash-next-coder-gsq-uncensored` (DatKurai) | IQ1_M | 58.7 GB | 29.9 GB | part in RAM | no |
| `qwen3.8-flash-next-gsq` | Q2_0 (the card's fastest) | 66.4 GB | 37.6 GB | too tight | no |
| `qwen3.8-flash-next-gsq-abliterated` (SC117) | Q2_0 | 66.8 GB | 38.0 GB | too tight | no |
| `deepseek-v4.1-flash-coder-gsq` | IQ2_XXS (half the experts) + Engram | 182.7 GB | 72 GB | no: rented | no |
| `deepseek-v4.1-flash-coder-gsq-uncensored` (Abiray) | IQ2_XXS + Engram | 182.7 GB | 72 GB | no: rented | no |
| `deepseek-v4.1-flash-gsq` | IQ2_XXS + Engram | 248.8 GB | 138 GB | no: rented | no |
| `deepseek-v4.1-flash-gsq-uncensored` (Abiray) | IQ2_XXS + Engram | 249.2 GB | 139 GB | no: rented | no |

All fit columns are from the model cards and file sizes: unproven in our lab, as we have yet to test.

Shared tables: Qwen4 and DeepSeek ship one lookup file (n-gram, Engram) used by every build, which llama.cpp expects as
the last shard of each build. The catalogue downloads it once per entry with `saveAs` set to that entry's shard name,
so no links are needed. Two entries that share a table each keep their own copy on disk (Qwen4: 21.8 GB each).
Abiray's DeepSeek files have the same names as ISTA's, so they are saved under `...-Uncensored-GSQ-RCO-...` names.

Left out: vision projectors (text only for now), the DSpark draft for Inkling, Strata (a third-party engine the cards
recommend; Lamplight only), and `alesha-pro` uploads (they use a control vector at load time, not changed weights).

Every new entry carries `"lightsmith": true`. `crates/brain/tests/parity.rs` leaves those ids out of Rust's answers before comparing with Bob's recorded ones, since Bob's catalogue never had them.

## Safety

- No uploader is on the blocked list.
- Chat templates read from Hugging Face's GGUF reader match the ISTA originals exactly for the Inkling, Qwen3.8 27B,
  Flash Next and Flash Next Coder uncensored files, and none holds links, shell or download words. Split Qwen4 and
  DeepSeek files are not read by Hugging Face, so the app's own template check is the first look at those.

## Engine (Lamplight) support

- Pinned Lamplight is `lamplight-50b12359` (llama.cpp b12359).
- Inkling GSQ-RCO: the card asks for llama.cpp b12611; our existing Inkling entries run on Brain Engine 44, so
  `engineMin: 44` is set. Whether b12359 plus Lamplight's patches reads these files is untested.
- Qwen4 35B-A3B: needs Qwen4 support (llama.cpp PR 33626); README rows show Qwen 4 on Lamplight 49 and next50, so
  `engineMin: 50`. The n-gram table as shard 2 is untested on Lamplight.
- DeepSeek V4.1: llama.cpp b11870 or newer, so b12359 should read it.
- Qwen3.8 27B and Flash Next: same architectures as entries already in the catalogue. Q2_0 is a newer file type;
  untested on Lamplight 50.

## Next step

1. Load test on npc (owner's yes, 8 Dec): the uncensored builds of Inkling, Qwen3.8 27B and Qwen 4 at 3 bits, plus
   the uncensored Flash Next Coder (about 120 GB). Handed to the runner thread with
   `/mnt/project-files/gsq-rco/npc-load-test.json` (links, names, bytes, sha256). Any file Lamplight can't
   read goes to Lamplight as a handoff, not a workaround here.
2. A person loads one in the real app.

Not yet checked in the app.
