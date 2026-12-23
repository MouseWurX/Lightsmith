#!/usr/bin/env python3
"""Add metadata keys and new tensors to a copy of a GGUF; every tensor it had keeps its bytes.

Word-table model 1b writes Lamplight's ple2 keys and tensors straight into the student GGUF (no checkpoint, no
converter). The header grows, so the file is not byte-identical, but every existing tensor's data is copied as it is
and checked by sha256. New tensors are written at the type given (F32, F16, BF16, I8, I32: never quantized here).
`set_tensor` rewrites one existing tensor's bytes in place at the same size, for the gate sweep.

The copying follows llama.cpp's gguf-py scripts/gguf_new_metadata.py (MIT), copy_with_new_metadata.
"""
import gc
import hashlib

import numpy as np

NP_OF = {"F32": np.float32, "F16": np.float16, "I8": np.int8, "I16": np.int16, "I32": np.int32}


def _field_value(field):
    import gguf

    val_type = field.types[0]
    sub = field.types[-1] if val_type == gguf.GGUFValueType.ARRAY else None
    return val_type, field.contents(), sub


def add(src, dst, keys=None, tensors=None, drop_keys=(), drop_tensors=()):
    """keys: {name: (value, GGUFValueType[, array item type])}; tensors: {name: (numpy array, type name)}. Existing keys of the same name
    are replaced; existing tensors of a name in `tensors` are refused (use set_tensor or drop_tensors first)."""
    import gguf

    keys, tensors = dict(keys or {}), dict(tensors or {})
    r = gguf.GGUFReader(src)
    arch = next((str(r.fields[k].contents()) for k in r.fields if k == gguf.Keys.General.ARCHITECTURE), None)
    w = gguf.GGUFWriter(dst, arch, endianess=r.endianess)
    for field in r.fields.values():
        if field.name == gguf.Keys.General.ARCHITECTURE or field.name.startswith("GGUF.") or field.name in drop_keys:
            continue
        if field.name in keys:
            continue
        vt, v, sub = _field_value(field)
        w.add_key_value(field.name, v, vt, sub_type=sub)
    for k, spec in keys.items():
        v, vt = spec[0], spec[1]
        sub = spec[2] if len(spec) > 2 else None
        if vt == gguf.GGUFValueType.ARRAY and sub is None:
            sub = gguf.GGUFValueType.FLOAT32 if isinstance(v[0], float) else gguf.GGUFValueType.INT32
        w.add_key_value(k, v, vt, sub_type=sub)
    old = [t for t in r.tensors if t.name not in drop_tensors]
    names = {t.name for t in old}
    clash = [n for n in tensors if n in names]
    if clash:
        raise SystemExit(f"{', '.join(clash)} already in {src}; drop them first or use set_tensor.")
    new = []
    for n, (arr, ty) in tensors.items():
        qt = gguf.GGMLQuantizationType[ty]
        a = np.ascontiguousarray(arr, dtype=NP_OF[ty]) if ty in NP_OF else np.ascontiguousarray(arr)
        new.append((n, a, qt))
    for t in old:
        w.add_tensor_info(t.name, t.data.shape, t.data.dtype, t.data.nbytes, t.tensor_type)
    for n, a, qt in new:
        w.add_tensor_info(n, a.shape, a.dtype, a.nbytes, qt)
    w.write_header_to_file()
    w.write_kv_data_to_file()
    w.write_ti_data_to_file()
    # The old tensors are copied from the file in 64 MB pieces, not through the reader's memory map: on Windows a
    # mapped 30 GB student counts whole in the process's working set and held the npc queue's RAM (run 10, 17 Dec).
    with open(src, "rb") as fh:
        for t in old:
            _copy_tensor(w, fh, int(t.data_offset), int(t.n_bytes))
    del r, old
    gc.collect()
    for _, a, _ in new:
        w.write_tensor_data(a)
    w.close()
    return check_same(src, dst, skip=set(drop_tensors))


def _copy_tensor(w, fh, offset, nbytes):
    """GGUFWriter.write_tensor_data for bytes read from a file: pads, copies in pieces, pads (same layout)."""
    import gguf

    fid = next(i for i, ts in enumerate(w.tensors) if len(ts) > 0)
    fout = w.fout[fid]
    ti = w.tensors[fid].pop(next(iter(w.tensors[fid])))
    assert ti.nbytes == nbytes
    w.write_padding(fout, fout.tell())
    fh.seek(offset)
    left = nbytes
    while left:
        b = fh.read(min(left, 64 << 20))
        if not b:
            raise SystemExit("The source file ended inside a tensor.")
        fout.write(b)
        left -= len(b)
    w.write_padding(fout, nbytes)
    w.state = gguf.gguf_writer.WriterState.WEIGHTS


def tensor_sha(path):
    """Each tensor's sha256, read from the file in 64 MB pieces (no whole-tensor copies in memory)."""
    import gguf

    r = gguf.GGUFReader(path)
    spans = [(t.name, int(t.data_offset), int(t.n_bytes)) for t in r.tensors]
    del r
    gc.collect()
    out = {}
    with open(path, "rb") as f:
        for name, off, n in spans:
            f.seek(off)
            h = hashlib.sha256()
            left = n
            while left:
                b = f.read(min(left, 64 << 20))
                if not b:
                    break
                h.update(b)
                left -= len(b)
            out[name] = h.hexdigest()
    return out


def check_same(src, dst, skip=()):
    """Every tensor of src (but `skip`) is in dst with the same bytes. Answers (same, differ)."""
    a, b = tensor_sha(src), tensor_sha(dst)
    differ = [n for n in a if n not in skip and a[n] != b.get(n)]
    return len(a) - len(differ) - len(set(skip) & set(a)), differ


def set_tensor(path, name, arr, ty):
    """Rewrite an existing tensor's bytes in place (same type and size), e.g. the ple2 gate for the sweep."""
    import gguf

    r = gguf.GGUFReader(path)
    t = next((x for x in r.tensors if x.name == name), None)
    if t is None:
        raise SystemExit(f"{name} is not in {path}.")
    data = np.ascontiguousarray(arr, dtype=NP_OF[ty]).tobytes()
    if len(data) != int(t.n_bytes):
        raise SystemExit(f"{name} is {t.n_bytes} bytes; the new value is {len(data)}.")
    off = t.data_offset
    del r, t
    gc.collect()
    with open(path, "r+b") as f:
        f.seek(off)
        f.write(data)
