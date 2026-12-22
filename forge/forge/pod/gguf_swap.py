#!/usr/bin/env python3
"""Write one trained tensor into an existing GGUF; every other byte stays the same.

Word-table training (Models spec word-table-train.md, "Export") trains one tensor, Qwen 4's word-pair table
(per_layer_token_embd). This copies the stock GGUF and overwrites only that tensor's bytes in place, at the stock
file's own type for that tensor, so the header, metadata and every other tensor are identical byte for byte. Turning
the change off is the stock file.

    python3 gguf_swap.py --gguf stock.gguf --table table.safetensors --out trained.gguf --report swap.json
        [--tensor per_layer_token_embd.weight] [--from-name <name in the safetensors>] [--ggml-lib libggml-base.so]

The trained tensor is read from the safetensors file (BF16, F16 or F32) row block by row block, so a 20.5B-weight
table never sits in memory whole. Types gguf-py can write (F32, F16, BF16, Q8_0, Q4_0, Q4_1, Q5_0, Q5_1 and a few
more) are written by gguf-py; any other type (K and IQ quants) by ggml's own ggml_quantize_chunk through --ggml-lib,
the Lamplight build's libggml-base. The report lists each tensor's sha256 in both files and says whether every tensor
but the trained one matched (spec check 1). Prints `progress` and `step` lines as Lab programs do (docs/lab-recipes.md).
"""
import argparse
import ctypes
import hashlib
import json
import os
import shutil
import struct
import sys

import numpy as np

DTYPES = {"BF16": 2, "F16": 2, "F32": 4}


def say(kind, text):
    print(f"{kind} {text}", flush=True)


def safetensors_header(path):
    with open(path, "rb") as f:
        n = struct.unpack("<Q", f.read(8))[0]
        head = json.loads(f.read(n))
    return head, 8 + n


def pick_source(head, wanted):
    names = [k for k in head if k != "__metadata__"]
    if wanted:
        if wanted not in head:
            raise SystemExit(f"{wanted} is not in the trained file (it has {', '.join(names[:5])}).")
        return wanted
    if len(names) != 1:
        raise SystemExit(f"The trained file holds {len(names)} tensors; name the one to write with --from-name.")
    return names[0]


def read_rows(path, data_start, info, r0, r1):
    """Rows r0..r1 of a 2-D safetensors tensor as float32."""
    dt = info["dtype"]
    if dt not in DTYPES:
        raise SystemExit(f"The trained tensor is {dt}; BF16, F16 or F32 are read.")
    rows, cols = info["shape"]
    w = DTYPES[dt]
    start = data_start + info["data_offsets"][0] + r0 * cols * w
    count = (r1 - r0) * cols
    with open(path, "rb") as f:
        f.seek(start)
        raw = f.read(count * w)
    if dt == "F32":
        return np.frombuffer(raw, dtype=np.float32).reshape(r1 - r0, cols)
    if dt == "F16":
        return np.frombuffer(raw, dtype=np.float16).astype(np.float32).reshape(r1 - r0, cols)
    u = np.frombuffer(raw, dtype=np.uint16).astype(np.uint32) << 16
    return u.view(np.float32).reshape(r1 - r0, cols)


class Ggml:
    """ggml_quantize_chunk from the engine's own library, for the types gguf-py can't write."""

    def __init__(self, lib):
        self.lib = ctypes.CDLL(lib)
        q = self.lib.ggml_quantize_chunk
        q.restype = ctypes.c_size_t
        q.argtypes = [ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_int64, ctypes.c_int64, ctypes.c_int64, ctypes.c_void_p]
        if hasattr(self.lib, "ggml_quantize_init"):
            self.lib.ggml_quantize_init.argtypes = [ctypes.c_int]

    def quantize(self, rows, qtype, row_bytes):
        if hasattr(self.lib, "ggml_quantize_init"):
            self.lib.ggml_quantize_init(int(qtype))
        src = np.ascontiguousarray(rows, dtype=np.float32)
        out = np.empty(rows.shape[0] * row_bytes, dtype=np.uint8)
        n = self.lib.ggml_quantize_chunk(int(qtype), src.ctypes.data, out.ctypes.data, 0, rows.shape[0], rows.shape[1], None)
        if n != out.size:
            raise SystemExit(f"ggml wrote {n} bytes for a block of {out.size}.")
        return out.tobytes()


def encode(rows, qtype, row_bytes, ggml):
    import gguf
    from gguf import quants

    T = gguf.GGMLQuantizationType
    if qtype == T.F32:
        return rows.astype(np.float32).tobytes()
    if qtype == T.F16:
        return rows.astype(np.float16).tobytes()
    try:
        out = quants.quantize(rows.astype(np.float32), qtype)
        return np.ascontiguousarray(out).tobytes()
    except (NotImplementedError, KeyError, AttributeError):
        if ggml is None:
            raise SystemExit(f"gguf-py can't write {qtype.name}; give --ggml-lib (the engine's libggml-base) to write it.")
        return ggml.quantize(rows, qtype, row_bytes)


def tensor_hashes(path):
    import gguf

    r = gguf.GGUFReader(path)
    out = {}
    with open(path, "rb") as f:
        for t in r.tensors:
            f.seek(t.data_offset)
            h = hashlib.sha256()
            left = int(t.n_bytes)
            while left:
                b = f.read(min(left, 64 << 20))
                h.update(b)
                left -= len(b)
            out[t.name] = h.hexdigest()
    return out


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--gguf", required=True, help="the stock GGUF")
    ap.add_argument("--table", required=True, help="safetensors holding the trained tensor")
    ap.add_argument("--out", required=True)
    ap.add_argument("--report", required=True)
    ap.add_argument("--tensor", default="per_layer_token_embd.weight", help="the tensor's name in the GGUF")
    ap.add_argument("--from-name", default="", help="the tensor's name in the safetensors (when it holds more than one)")
    ap.add_argument("--ggml-lib", default="")
    ap.add_argument("--rows", type=int, default=1 << 18, help="rows written per block")
    a = ap.parse_args(argv)
    import gguf

    say("step", "Reading the stock file")
    reader = gguf.GGUFReader(a.gguf)
    target = next((t for t in reader.tensors if t.name == a.tensor), None)
    if target is None:
        raise SystemExit(f"{a.tensor} is not in {os.path.basename(a.gguf)}.")
    cols = int(target.shape[0])
    rows = int(np.prod([int(x) for x in target.shape[1:]])) if len(target.shape) > 1 else 1
    qtype = gguf.GGMLQuantizationType(int(target.tensor_type))
    row_bytes = int(target.n_bytes) // rows
    head, data_start = safetensors_header(a.table)
    src = pick_source(head, a.from_name)
    info = head[src]
    if list(info["shape"]) != [rows, cols]:
        raise SystemExit(f"The trained tensor is {info['shape']}; the stock {a.tensor} is [{rows}, {cols}].")
    ggml = Ggml(a.ggml_lib) if a.ggml_lib else None
    del reader

    say("step", "Copying the stock file")
    part = a.out + ".part"
    shutil.copyfile(a.gguf, part)
    say("step", f"Writing {a.tensor} as {qtype.name}")
    with open(part, "r+b") as f:
        for r0 in range(0, rows, a.rows):
            r1 = min(rows, r0 + a.rows)
            block = encode(read_rows(a.table, data_start, info, r0, r1), qtype, row_bytes, ggml)
            if len(block) != (r1 - r0) * row_bytes:
                raise SystemExit(f"Rows {r0}-{r1} came out {len(block)} bytes, not {(r1 - r0) * row_bytes}.")
            f.seek(target.data_offset + r0 * row_bytes)
            f.write(block)
            say("progress", f"{0.1 + 0.6 * r1 / rows:.4f}")
    say("step", "Checking every tensor against the stock file")
    before, after = tensor_hashes(a.gguf), tensor_hashes(part)
    say("progress", "0.95")
    others = [n for n in before if n != a.tensor]
    differ = [n for n in others if before[n] != after.get(n)]
    same_size = os.path.getsize(a.gguf) == os.path.getsize(part)
    ok = not differ and same_size and set(before) == set(after)
    report = {
        "ok": ok,
        "tensor": a.tensor,
        "type": qtype.name,
        "rows": rows,
        "cols": cols,
        "trainedChanged": before[a.tensor] != after[a.tensor],
        "othersSame": len(others) - len(differ),
        "othersDiffer": differ,
        "sameSize": same_size,
        "sha256": {"stock": before, "trained": after},
        "summary": [
            f"{a.tensor} written as {qtype.name} ({rows:,} rows).",
            f"{len(others) - len(differ)} of {len(others)} other tensors byte-identical to the stock file." if not differ else f"{len(differ)} other tensors differ from the stock file: {', '.join(differ[:5])}.",
        ],
    }
    with open(a.report, "w") as f:
        json.dump(report, f, indent=1)
    if not ok:
        os.remove(part)
        raise SystemExit("The trained file does not match the stock file outside the trained tensor; nothing was kept.")
    os.replace(part, a.out)
    say("progress", "1")
    return 0


if __name__ == "__main__":
    sys.exit(main())
