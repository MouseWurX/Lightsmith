# The Forge ways: what run.sh calls, and what each script must do

Lightsmith owns the Forge's plumbing: the Lab's form writes the plan, `run.sh` runs each way at the right point and
handles the models, downloads (through the watchdog), reports and failures. The science of each way (how to blend,
how to stitch, how to teach a model to need fewer experts) is the Models project's: it lands as the script named below,
in this folder. Until a script is here, the Lab shows the way as waiting on the Forge and its purchase card refuses
any plan that uses it; `run.sh` also stops such a run before anything is cut.

Every script exits 0 on success and anything else on failure (the run stops and says so). It writes its report as
JSON to `--report`. It never deletes its inputs. It reads models as Hugging Face folders (`config.json` plus
safetensors) and writes one in the same form. It needs only what the pod already has (torch, transformers,
safetensors).

| Way | Script | When run.sh calls it | Arguments |
|---|---|---|---|
| Fold experts | `fold.py` (here since Forge build 21) | after a rung's cut, before its heal | `--src <uncut> --cut <cut, changed in place> --counts <counts files>` (Ergo: `[--similar <counts>.similar.pt]`, match by output) |
| Blend two models | `blend.py` | after a rung's heal (and surgery), before it is counted and exported | `--a <this model> --b <the other model> --parent <the model both were cut from> --share <0.1..0.9, the other model's share> --out <new folder> --report <json>` |
| Stitch models in as experts | `stitch.py` | before the first rung; the first model is the stitched one, taught back whole (no experts cut) | `--experts <dir,dir,...> (2 to 8) --base <the plan's teacher> --out <new folder> --report <json>` |
| Teach it to need fewer experts | `fewer.py` | after a rung's cut, before its heal (the heal then trains at that setting) | `--model <cut, changed in place> --top-k <experts per word> --check-at <k,k,...> --report <json>` |

Models named in a plan: `forge:<name>` is a model the Forge made, with its full weights on the volume
(`bobs/<name>/model`); `hf:<owner>/<repo>` is downloaded on the GPU through the watchdog's speed check.

The plan's fields, as the Lab writes them (`brain/src/forge_ways.rs`): `blend { with, share }`, `stitch { experts }`,
`fewer { top_k, check_at }`, and `fold: true` on a rung. If a script needs another field or shape, change it here and
in `forge_ways.rs` together.
