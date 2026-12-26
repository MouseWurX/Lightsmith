# Handoff: split models, and models with a lookup table in its own file

Asked for with DeepSeek V4.1 Flash 1214 IQ1_M (ISTA-DASLab): five parts, where part 1 is 6 MB and holds no weights,
and a 111 GB "Engram" table in a separate file.

## Places in the code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), Engine install and pin: `engine/parts.rs`, `engine/args.rs` `place_split`,
  `engine/extras.rs` `GUPPI_PART1_TO_BE`.
- `crates/brain/src/models.rs` `whole_models`, `inspect_model`, `own_entry`; `model_find.rs` `big_enough`.

## Where it stands

- **Found.** A small part counts when its set has a large file, so the small first part is no longer skipped by the model scan
  or the drive search. Models lists the parts as one file ("... (5 parts)") and doesn't offer the table as a model.
  Adding any part adds the whole model; a missing part is named.
- **The table.** A model whose header has `<arch>.ple.` keys and no `per_layer_token_embd.weight` in its parts needs
  the table as a file. It is found in the model's folder by name (another release's table has the same shape and other
  values, so it is not taken) and passed with `--ple`. Without it, adding says what is needed and loading says why not.
- **Sizes.** Memory planning uses the bytes held in memory: every part, never the table, which is read from the drive.
- **Placement.** Up to Lamplight 56 its own memory plan (GUPPI) reads part 1 only. For a model with weights in later parts the
  launcher switches it off (`LLAMA_GUPPI=0`, `--fit off`) and places the model by its real size. The experts' flags are
  those of the run of this model on Lamplight 55 and a 24 GB card, with 1,536 MB of spare card room as Lamplight
  advises. Lamplight's PR 254 reads every part; check `GUPPI_PART1_TO_BE` when a newer release is pinned.
- A placement, step or `--ple` set by hand wins.

## Next step

- Load it on a real PC and ask it something. Not yet checked in the app. A 16 GB card and 32 GB of RAM hold a fraction
  of the 121 GB, so the rest is read from the drive for every answer; expect well under one token a second (IQ1_S held
  to 32 GB wrote about half a token a second in the Models project's test).
- Pictures (`mmproj`) and the DSpark draft model of this release are not downloaded and not set up.
- Vulkan and Mac: placed the same way without the expert cache; unproven in our lab, as we have yet to test.
- On Windows the launcher reads no RAM figures (`engine/mod.rs` `here` reads `/proc`), so rules that compare a model
  with RAM don't apply there. That was so before this change.
