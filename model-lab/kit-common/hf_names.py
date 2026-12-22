#!/usr/bin/env python3
"""GGUF file names on Hugging Face must carry a standard quant type (owner, 20 Dec 2026).

Why: a GGUF whose name has no type Hugging Face knows (Q4_K_M, IQ3_XXS, Q8_0, MXFP4, BF16 ...) makes the repo page say
"We're not able to determine the quantization variants" and hides the file from the quant picker and the
hardware-compatibility table. Our own tags (WQH, WBH, WICK, NARIQ, GSQ-RCO ...) go beside the standard type, never
instead of it: Qwen3.5-4B-WICK-2-IQ2_XXS.gguf, not WICK-2.gguf.

  hf_names.py check NAME...          exit 1 and list each GGUF name with no standard type (uploads call this first)
  hf_names.py audit OWNER            list every repo of OWNER and its GGUFs that break the rule (token: HF_TOKEN or
                                     the hf login; private repos show only with a token)
  hf_names.py rename REPO OLD=NEW... one commit on REPO: server-side copy of each OLD to NEW, then delete OLD (no
                                     re-upload, nothing lost). A sidecar OLD-stem.* (such as WICK-2.base) moves with
                                     it, and README.md and *sha256*.txt get OLD replaced by NEW. --dry-run shows it.
  hf_names.py self-test

imatrix files (imatrix*.gguf, *imatrix.gguf) are not models and are left alone: Hugging Face does not flag them.
kit-common/safety.sh has the same rule as kc_hf_name_ok for pod scripts with no Python step before the upload.
From Bob PR 511 (MouseWurX/Bob, Models, 20 Dec 2026), unchanged but this note.
"""
import os
import re
import sys

# ggml's type names, as llama-quantize and Hugging Face's GGUF parser spell them, plus the size marks after them.
TYPES = ("F64 F32 F16 BF16 Q8_0 Q8_1 Q6_K Q5_0 Q5_1 Q5_K Q4_0 Q4_1 Q4_K Q3_K Q2_K IQ4_NL IQ4_XS IQ3_XXS IQ3_XS IQ3_S IQ3_M "
         "IQ2_XXS IQ2_XS IQ2_S IQ2_M IQ1_S IQ1_M TQ1_0 TQ2_0 MXFP4").split()
_ALT = "|".join(sorted(TYPES, key=len, reverse=True))
STD = re.compile(r"(?:^|[-._])(?:" + _ALT + r")(?:_(?:XXS|XS|S|M|L|XL|XXL))?(?=$|[-.]|_(?![A-Z0-9]))")
SPLIT = re.compile(r"-\d{5}-of-\d{5}$")


def exempt(name):
    base = os.path.basename(name).lower()
    return not base.endswith(".gguf") or base.startswith("imatrix") or base.endswith("imatrix.gguf")


def has_std_type(name):
    """True when a GGUF file name holds a standard quant type (or is not a model GGUF)."""
    if exempt(name):
        return True
    stem = SPLIT.sub("", os.path.basename(name)[:-5])
    return bool(STD.search(stem))


def check(names):
    bad = [n for n in names if not has_std_type(n)]
    for n in bad:
        print(f"{n}: no standard quant type in the name (add one such as Q4_K_M or IQ2_XXS beside our own tag)")
    return 1 if bad else 0


def audit(owner):
    import huggingface_hub as h
    api = h.HfApi()
    found = 0
    for m in api.list_models(author=owner, full=True):
        files = [s.rfilename for s in (m.siblings or [])]
        bad = [f for f in files if not has_std_type(f)]
        if bad:
            found += len(bad)
            print(f"{m.id} ({'private' if m.private else 'public'}): " + ", ".join(bad))
    print(f"{found} GGUF file(s) without a standard quant type")
    return 1 if found else 0


def rename(repo, pairs, dry):
    import huggingface_hub as h
    api = h.HfApi()
    files = set(api.list_repo_files(repo))
    moves = {}
    for p in pairs:
        old, new = p.split("=", 1)
        if old not in files:
            sys.exit(f"{old} is not in {repo}")
        if not has_std_type(new):
            sys.exit(f"{new} still has no standard quant type")
        moves[old] = new
        o_stem, n_stem = old[:-5], new[:-5]
        for f in files:   # sidecars: WICK-2.base -> WICK-2-IQ2_XXS.base
            if f != old and f.startswith(o_stem + ".") and not f.endswith(".gguf"):
                moves[f] = n_stem + f[len(o_stem):]
    clash = [n for n in moves.values() if n in files]
    if clash:
        sys.exit("already in the repo: " + ", ".join(clash))
    ops = [h.CommitOperationCopy(src_path_in_repo=o, path_in_repo=n) for o, n in moves.items()]
    ops += [h.CommitOperationDelete(path_in_repo=o) for o in moves]
    for f in sorted(files):   # text records that name the files
        if f == "README.md" or ("sha256" in f.lower() and f.endswith(".txt")):
            text = open(h.hf_hub_download(repo, f, force_download=True), encoding="utf-8").read()
            new_text = text
            for o, n in sorted(moves.items(), key=lambda kv: -len(kv[0])):
                new_text = re.sub(r"(?<![\w.-])" + re.escape(o) + r"(?![\w-])", n, new_text)
            if new_text != text:
                ops.append(h.CommitOperationAdd(path_in_repo=f, path_or_fileobj=new_text.encode("utf-8")))
    for o, n in moves.items():
        print(f"{o} -> {n}")
    print("records updated:", ", ".join(op.path_in_repo for op in ops if isinstance(op, h.CommitOperationAdd)) or "none")
    if dry:
        print("dry run: nothing changed")
        return 0
    c = api.create_commit(repo, operations=ops, commit_message="Put a standard quant type in each GGUF name (copy, then delete the old name)")
    after = {s.rfilename: s for s in api.model_info(repo, revision=c.oid, files_metadata=True).siblings}
    missing = [n for n in moves.values() if n not in after] + [o for o in moves if o in after]
    if missing:
        sys.exit("check failed after the commit: " + ", ".join(missing))
    print(f"commit {c.oid}")
    for o, n in moves.items():
        s = after[n]
        print(f"  {n}  {s.size} bytes  sha256 {s.lfs.sha256 if s.lfs else '-'}")
    return 0


def self_test():
    good = ["Qwen4-35B-A3B-Uncensored-Q4_K_M.gguf", "x-Q8_0-00001-of-00002.gguf", "a-IQ2_XXS.gguf", "b-MXFP4.gguf",
            "c-BF16-00003-of-00003.gguf", "Wicked-Ergot-35B-REAP50-WBH-Q3_K_M-12GB.gguf", "WICK-2-IQ2_XXS.gguf",
            "UD-Q4_K_XL.gguf", "q.IQ4_NL.gguf", "imatrix.gguf", "foo-imatrix.gguf", "README.md"]
    bad = ["WICK-2.gguf", "NARIQ-1.6.gguf", "HEAL-WICK-2.gguf", "m-q4_k_m.gguf", "m-Q4KM.gguf", "m-WQH4.gguf",
           "m-XQ4_K_M.gguf", "m-Q4_K_MX.gguf"]
    wrong = [n for n in good if not has_std_type(n)] + [n for n in bad if has_std_type(n)]
    print("self-test", "failed: " + ", ".join(wrong) if wrong else "ok")
    return 1 if wrong else 0


if __name__ == "__main__":
    a = sys.argv[1:]
    if not a:
        sys.exit(__doc__)
    if a[0] == "check":
        sys.exit(check(a[1:]))
    if a[0] == "audit":
        sys.exit(audit(a[1]))
    if a[0] == "rename":
        dry = "--dry-run" in a
        rest = [x for x in a[1:] if x != "--dry-run"]
        sys.exit(rename(rest[0], rest[1:], dry))
    if a[0] == "self-test":
        sys.exit(self_test())
    sys.exit(__doc__)
