# Before and after maps of a cut and healed model

Asked for by the Models project (23 Dec 2026): maps of a mixture-of-experts model as it was, after experts were cut and
after the heal, for the model cards. Lab, Interpretability, Before and after maps.

## Where it is

- `crates/brain/src/lab_maps.rs` (numbers, routes), `lab_maps_pic.rs` (pictures), `lab_unpack.rs` (1 to 4 bit types)
- `crates/pages/lab/src/tools/maps.rs` (the page)
- Tests: `crates/brain/tests/lab_maps.rs`, `crates/pages/lab/tests/maps.rs`; the readers in `lab_fit_heal.rs`

## How it works

1. Only the GGUF files are read: 8 rows of each expert's tensors, the same rows in every file. No model runs.
2. Each kept expert is matched to its original by the keep list (given, or beside the cut file), else by the weights.
   Layers may keep different numbers, have empty places after the kept ones, or have no experts.
3. Change is the size of the difference as a share of the original's size. Strength is an expert's size against its
   layer's average. Attention, shared experts and the router are followed by layer.
4. `<lab>/maps/<id>/` keeps `map.json` (every number), `about.json` and four PNG files.

The fNRI weight and change maps use the same readers, so they now take split files, uneven cuts and the small types too.

## Limits

- GGUF only. Convert safetensors to a BF16 GGUF first. A heal kept as an adapter must be merged first.
- Make maps from BF16. Rounding alone, on random numbers with llama.cpp's own packing and no importance matrix, moved
  weights by: Q8_0 0.5%, Q6_K 1.7%, Q5_K 3.5%, Q4_K 7%, MXFP4 11%, Q3_K 14%, IQ3_XXS 18%, Q2_K 27%, IQ2_XXS 34%,
  Q1_0 60%, Q2_0 72%. Real weights will differ.
- Three empty stretched files of each model's real shape, debug build, 4-core cloud machine, no drive time: Qwen 4 35B-A3B
  48 s, Cascade 3 30B-A3B 13 s, NemoChonk Nano 95B-A7B 71 s. The drive adds to that; on a hard drive, probably a lot.

## Not yet done

- Not yet checked in the app, and never run on a real model. Next: one BF16 set (original, cut, healed) from Models.
- Whether the tensor names of all three architectures hold was judged from real files' headers only.

## Credit

The 1 to 4 bit readers and grids follow llama.cpp's `ggml-quants.c` (MIT). The test bytes were packed by llama.cpp itself.
