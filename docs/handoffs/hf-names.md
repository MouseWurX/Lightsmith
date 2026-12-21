# Standard quant types in Hugging Face file names

Owner's rule (20 Dec 2026, via Models, handoffs issue 95): every GGUF uploaded to Hugging Face carries a standard quant
type Hugging Face knows in its file name (Q4_K_M, IQ2_XXS, Q8_0, MXFP4, BF16 ...). Our own tags (WICK, GSQ-RCO ...) go
beside it, never instead. Bob did the same in Bob PR 511; this is its port.

## Where it is in the code map

- `model-lab/kit-common/hf_names.py`: check, audit, rename, self-test (copied from Bob PR 511).
- `model-lab/kit-common/safety.sh`: `kc_hf_name_ok FILE...` for pod scripts.
- `model-lab/kit-common/safety_check.py`: refuses a kit script that uploads (`hf upload`, `upload_file(` ...) without
  `kc_hf_name_ok` or `hf_names.py check`.
- `model-lab/forge/pod/run.sh` `publish_dir`: checks every `*.gguf` in the folder against `$IN/kit-common/hf_names.py`
  and refuses the upload on a bad name or a missing checker.
- The brain has no Hugging Face upload of its own (checked 21 Dec): only the Forge's pod uploads.

## Where it stands

Done. `model-lab/kit-common/test-watchdog.sh` covers it (28 checks pass), and a stand-in run of `publish_dir` refused
`WICK-2.gguf` and uploaded `WICK-2-IQ2_XXS.gguf`. Not yet run on a rented card.

## Next step

None planned. `hf_names.py audit MouseWurX` (with a token) would list any names already on Hugging Face that break the
rule; renaming those is the owner's call.
