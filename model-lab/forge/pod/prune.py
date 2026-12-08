#!/usr/bin/env python3
"""Cut experts out of a Qwen3.6-35B-A3B style checkpoint (safetensors) to make a smaller Bob. GPT-OSS too (14 Nov 2026):
the official MXFP4 files are cut as they are (the packed experts are expert-first as well), e.g. the 120B to the 38B.

Works on the raw bytes, so it needs no torch and copes with any dtype: every expert tensor is
[num_experts, ...] with the expert first, so keeping experts means copying whole contiguous slices.

Usage:
  prune.py --src <hf model dir> --dst <out dir> --counts <expert-counts.json> --keep 176 [--name 24Bob]
  --counts: JSON from the lab's count-experts.mjs or pod/count.py: {"experts": 256, "layers": [[count per expert]...]}
            Any layer with no counts keeps its busiest experts by the average of the other layers (falls back to the first K).
  --keep-file: instead of --counts/--keep, a JSON {"layers": [[expert ids to keep]...]}

Ergo (Lightsmith, 7 Dec 2026; layout in ergo.py): its experts are expert first like the others, except the router
(gate_kernel [width, experts]), which is cut by column. Two more ways, Ergo only (they need its router bias):
  --mask       0-bit cut with router masking: layers may keep different numbers of experts. The file holds as many
               slots as the layer that keeps the most; a layer that keeps fewer fills its spare slots with zeros and
               masks them in the router (bias ergo.MASK), so they are never picked and cost no work.
  --mask-only  nothing is cut: every expert stays and the cut ones are only masked in the router, to try a cut before
               making it. Only the files holding a router bias are written again; the rest are linked (or copied).
"""
import argparse, json, os, re, shutil, struct, sys, hashlib

EXPERT_RE = re.compile(r"^model\.language_model\.layers\.(\d+)\.mlp\.(experts\.(gate_up_proj|down_proj)|gate\.weight)$")
# transformers 5 saves experts one by one instead: ...mlp.experts.<n>.(gate|up|down)_proj.weight
# GPT-OSS (14 Nov 2026): model.layers.N.mlp.experts.{gate_up_proj,down_proj}[_bias|_blocks|_scales] and mlp.router.{weight,bias};
# every one has the expert first ([E, ...]; MXFP4 blocks/scales too), so the same byte slicing keeps them, packed or not.
GPT_OSS_RE = re.compile(r"^model\.layers\.(\d+)\.mlp\.(experts\.(gate_up_proj|down_proj)(_bias|_blocks|_scales)?|router\.(weight|bias))$")
PER_EXPERT_RE = re.compile(r"^(model\.language_model\.layers\.(\d+)\.mlp\.experts\.)(\d+)(\..+)$")
SHARD_BYTES = 4 * 1024**3
import ergo as ERGO

def read_header(path):
    with open(path, "rb") as f:
        n = struct.unpack("<Q", f.read(8))[0]
        return json.loads(f.read(n)), 8 + n

def dtype_size(dt):
    return {"F64": 8, "I64": 8, "F32": 4, "I32": 4, "BF16": 2, "F16": 2, "I16": 2, "U8": 1, "I8": 1, "BOOL": 1, "F8_E4M3": 1, "F8_E5M2": 1}[dt]

def mask_bytes(dt, n):
    """n copies of ergo.MASK in the tensor's own type."""
    if dt == "F32": one = struct.pack("<f", ERGO.MASK)
    elif dt == "BF16": one = struct.pack("<f", ERGO.MASK)[2:]
    elif dt == "F16": one = struct.pack("<e", ERGO.MASK)
    else: sys.exit(f"router masking: a router bias stored as {dt} can't hold the mask")
    return one * n

def read_bytes(src, start, size):
    with open(src, "rb") as g:
        g.seek(start); return g.read(size)

def shards_of(src):
    idx_path = os.path.join(src, "model.safetensors.index.json")
    return sorted(set(json.load(open(idx_path))["weight_map"].values())) if os.path.exists(idx_path) else ["model.safetensors"]

def mask_only(args, cfg, keep, moe, n_experts):
    """--mask-only: copy the model with the cut experts masked in the router and nothing else changed."""
    os.makedirs(args.dst, exist_ok=True)
    masked = {li: sorted(set(range(n_experts)) - set(keep[li])) for li in moe}
    for shard in shards_of(args.src):
        sp, dp = os.path.join(args.src, shard), os.path.join(args.dst, shard)
        header, base = read_header(sp)
        hits = [t for t in header if t != "__metadata__" and (m := ERGO.EXPERT_FIRST.match(t)) and m.group(2) == "router_bias" and int(m.group(1)) in masked]
        if not hits:
            if os.path.exists(dp): os.remove(dp)
            try: os.link(sp, dp)
            except OSError: shutil.copy(sp, dp)
            continue
        with open(sp, "rb") as f, open(dp + ".part", "wb") as g:
            g.write(f.read(base))  # the same header: only bytes inside the router biases change
            for tname, info in sorted(((t, i) for t, i in header.items() if t != "__metadata__"), key=lambda x: x[1]["data_offsets"][0]):
                a, b = info["data_offsets"]
                f.seek(base + a); data = bytearray(f.read(b - a))
                if tname in hits:
                    li = int(ERGO.EXPERT_FIRST.match(tname).group(1)); sz = dtype_size(info["dtype"]); m1 = mask_bytes(info["dtype"], 1)
                    for e in masked[li]: data[e * sz:(e + 1) * sz] = m1
                g.seek(base + a); g.write(data)
        os.replace(dp + ".part", dp)
    for fn in os.listdir(args.src):
        if fn.endswith(".safetensors") or fn == "config.json": continue
        p = os.path.join(args.src, fn)
        if os.path.isfile(p): shutil.copy(p, os.path.join(args.dst, fn))
    cfg["bob"] = {"name": args.name, "masked": {str(k): v for k, v in masked.items()}, "experts_before": n_experts, "keep": keep}
    json.dump(cfg, open(os.path.join(args.dst, "config.json"), "w"), indent=2)
    json.dump({"name": args.name, "experts": n_experts, "layers": keep, "masked_only": True}, open(os.path.join(args.dst, "bob-keep.json"), "w"))
    n = sum(len(v) for v in masked.values())
    print(f"{args.name}: {n} experts masked in the router over {len(masked)} layers, nothing cut (kept {min(len(keep[l]) for l in moe)} to {max(len(keep[l]) for l in moe)} a layer) -> {args.dst}")

def keep_lists(args, n_layers, n_experts):
    if args.keep_file:
        kf = json.load(open(args.keep_file))
        # {"layers": [...]} (bob-keep.json, keep.py) or {"keep": [...]} (the Lab's REAP keep lists, e.g. keep-32-v2.json for the 38B)
        kl = kf.get("layers") if isinstance(kf.get("layers"), list) else kf.get("keep")
        if not isinstance(kl, list): sys.exit(f"{args.keep_file}: no keep list (need \"layers\" or \"keep\": one list of expert ids per layer)")
        return [sorted(int(e) for e in row) if row else None for row in kl]
    rows = score_rows(args, n_experts)
    out = []
    for li in range(n_layers):
        out.append(sorted(ranked(rows, li, n_experts)[: args.keep]))
    return out


def score_rows(args, n_experts):
    """Each layer's per-expert score from --counts, judged --by counts, reap or mass (None for a layer with none)."""
    c = json.load(open(args.counts))
    assert c["experts"] == n_experts, f"counts are for {c['experts']} experts, model has {n_experts}"
    rows = c["layers"]
    if args.by != "counts":  # judge by the REAP score (mass per pick) or by mass; see reap.py and keep.py
        assert c.get("mass"), f"{args.counts} has no REAP scores; count it again with --reap, or cut --by counts"
        rows = [None if not m else (m if args.by == "mass" else [(x / n if n else 0.0) for x, n in zip(m, r)]) for m, r in zip(c["mass"], rows)]
    return rows


def ranked(rows, li, n_experts):
    """Layer li's experts, best first (a layer with no score uses the average over the layers)."""
    have = [r for r in rows if r]
    row = rows[li] if li < len(rows) and rows[li] else ([sum(r[e] for r in have) / len(have) for e in range(n_experts)] if have else [0.0] * n_experts)
    return sorted(range(n_experts), key=lambda e: (-row[e], e))

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--src", required=True); ap.add_argument("--dst", required=True)
    ap.add_argument("--counts"); ap.add_argument("--keep", type=int); ap.add_argument("--keep-file"); ap.add_argument("--by", default="counts", choices=["counts", "reap", "mass"])
    ap.add_argument("--name", default="Bob")
    ap.add_argument("--mask", action="store_true", help="Ergo: layers may keep different numbers; spare slots are zero and masked in the router")
    ap.add_argument("--mask-only", action="store_true", help="Ergo: cut nothing, only mask the cut experts in the router")
    ap.add_argument("--whole-layers", default="", help="layers that keep more, e.g. 1,2,62,63 (Models' Ergo rule: the edge layers are the most sensitive); needs --mask")
    ap.add_argument("--edge-keep", type=int, default=0, help="with --whole-layers: those layers keep this many (Models, 8 Dec: the plan's highest keep count; their own list plus the best others by --counts). 0: every expert")
    args = ap.parse_args()
    if not args.keep_file and not (args.counts and args.keep): sys.exit("need --counts and --keep, or --keep-file")
    cfg = json.load(open(os.path.join(args.src, "config.json")))
    tc = cfg.get("text_config", cfg)
    gpt_oss = cfg.get("model_type") == "gpt_oss"
    ergo = ERGO.is_ergo(cfg)
    if (args.mask or args.mask_only) and not ergo: sys.exit("--mask and --mask-only need a router with a bias to mask with (Ergo)")
    e_key = "num_local_experts" if gpt_oss else "num_experts"
    n_layers, n_experts, top_k = tc["num_hidden_layers"], tc[e_key], tc.get("num_experts_per_tok", tc.get("experts_per_token"))
    keep = keep_lists(args, n_layers, n_experts)
    moe = ERGO.moe_layers(tc) if ergo else list(range(n_layers))  # Ergo's dense first layer has no experts to keep
    keep = list(keep) + [None] * (n_layers - len(keep))
    whole = [int(x) for x in args.whole_layers.split(",") if x.strip()]
    if whole and not (args.mask or args.mask_only): sys.exit("--whole-layers keeps different numbers per layer: cut with --mask")
    if whole and args.edge_keep and not args.counts: sys.exit("--edge-keep picks the extra experts by score: give --counts")
    edge_rows = score_rows(args, n_experts) if whole and args.edge_keep else None
    for li in whole:
        if li not in moe: continue
        if not args.edge_keep or args.edge_keep >= n_experts: keep[li] = list(range(n_experts)); continue
        have = list(keep[li] or [])
        for e in ranked(edge_rows, li, n_experts):
            if len(have) >= args.edge_keep: break
            if e not in have: have.append(e)
        keep[li] = sorted(have)
    for li in moe:
        k = keep[li] if li < len(keep) else None
        assert k and len(set(k)) == len(k) and 0 <= min(k) and max(k) < n_experts, f"bad keep list for layer {li}"
        assert len(k) >= top_k, f"layer {li} keeps {len(k)} experts but the model picks {top_k} per word"
    ks = {len(keep[li]) for li in moe}
    if args.mask_only: return mask_only(args, cfg, keep, moe, n_experts)
    if len(ks) != 1 and not args.mask: sys.exit(f"every layer must keep the same number of experts, got {sorted(ks)}" + (" (or cut with --mask: spare slots masked in the router)" if ergo else ""))
    K = max(ks)
    os.makedirs(args.dst, exist_ok=True)

    shards = shards_of(args.src)
    out_shard, out_tensors, out_buf, out_size, weight_map, total = 0, {}, [], 0, {}, 0
    out_files = []

    def flush():
        nonlocal out_shard, out_tensors, out_buf, out_size
        if not out_tensors: return
        name = f"model-{out_shard + 1:05d}.safetensors"
        header = {"__metadata__": {"format": "pt"}}
        off = 0
        for tname, (dt, shape, data_parts) in out_tensors.items():
            size = sum(len(p) if isinstance(p, (bytes, bytearray, memoryview)) else p[2] for p in data_parts)
            header[tname] = {"dtype": dt, "shape": shape, "data_offsets": [off, off + size]}
            off += size
        hb = json.dumps(header, separators=(",", ":")).encode()
        pad = (8 - len(hb) % 8) % 8
        with open(os.path.join(args.dst, name), "wb") as f:
            f.write(struct.pack("<Q", len(hb) + pad)); f.write(hb); f.write(b" " * pad)
            for tname, (dt, shape, data_parts) in out_tensors.items():
                for p in data_parts:
                    if isinstance(p, (bytes, bytearray, memoryview)): f.write(p)
                    else:
                        src, start, size = p
                        with open(src, "rb") as g:
                            g.seek(start)
                            left = size
                            while left:
                                chunk = g.read(min(left, 64 * 1024**2)); f.write(chunk); left -= len(chunk)
                weight_map[tname] = name
        out_files.append(name)
        out_shard += 1; out_tensors = {}; out_size = 0

    def add(tname, dt, shape, parts, size):
        nonlocal out_size, total
        if out_size + size > SHARD_BYTES and out_tensors: flush()
        out_tensors[tname] = (dt, shape, parts); out_size += size; total += size

    cut = 0
    for shard in shards:
        sp = os.path.join(args.src, shard)
        header, base = read_header(sp)
        for tname, info in header.items():
            if tname == "__metadata__": continue
            dt, shape, (a, b) = info["dtype"], info["shape"], info["data_offsets"]
            if ergo:
                m1, m2 = ERGO.EXPERT_FIRST.match(tname), ERGO.EXPERT_LAST.match(tname)
                if not (m1 or m2):
                    add(tname, dt, shape, [(sp, base + a, b - a)], b - a); continue
                li = int((m1 or m2).group(1)); kl = keep[li]; spare = K - len(kl)
                if m1:  # expert first: whole slices, then the spare slots (zeros; the router bias gets the mask)
                    assert shape[0] == n_experts, f"{tname}: expected {n_experts} experts first, got {shape}"
                    per = (b - a) // n_experts
                    parts = [(sp, base + a + e * per, per) for e in kl]
                    if spare: parts.append(mask_bytes(dt, spare) if m1.group(2) == "router_bias" else bytes(per * spare))
                    add(tname, dt, [K] + shape[1:], parts, per * K)
                else:  # the router, expert last: [width, experts] cut by column
                    assert shape[-1] == n_experts, f"{tname}: expected {n_experts} experts last, got {shape}"
                    sz = dtype_size(dt); raw = read_bytes(sp, base + a, b - a); row = n_experts * sz
                    out = bytearray()
                    for r in range(len(raw) // row):
                        line = raw[r * row:(r + 1) * row]
                        for e in kl: out += line[e * sz:(e + 1) * sz]
                        out += bytes(spare * sz)
                    add(tname, dt, shape[:-1] + [K], [bytes(out)], len(out))
                cut += 1; continue
            m = (GPT_OSS_RE if gpt_oss else EXPERT_RE).match(tname)
            if not m:
                pm = PER_EXPERT_RE.match(tname)
                if pm:
                    li, e = int(pm.group(2)), int(pm.group(3))
                    if e not in keep[li]: cut += 1; continue
                    tname = f"{pm.group(1)}{keep[li].index(e)}{pm.group(4)}"
                add(tname, dt, shape, [(sp, base + a, b - a)], b - a); continue
            li = int(m.group(1))
            assert shape[0] == n_experts, f"{tname}: expected {n_experts} experts first, got {shape}"
            per = (b - a) // n_experts
            parts = [(sp, base + a + e * per, per) for e in keep[li]]
            add(tname, dt, [K] + shape[1:], parts, per * K)
            cut += 1
    flush()
    with open(os.path.join(args.dst, "model.safetensors.index.json"), "w") as f:
        json.dump({"metadata": {"total_size": total}, "weight_map": weight_map}, f, indent=1)

    for fn in os.listdir(args.src):
        if fn.endswith(".safetensors") or fn == "model.safetensors.index.json" or fn == "config.json": continue
        p = os.path.join(args.src, fn)
        if os.path.isfile(p): shutil.copy(p, os.path.join(args.dst, fn))
    tc[e_key] = K
    cfg["bob"] = {"name": args.name, "experts_kept": K, "experts_before": n_experts, "keep": keep}
    if ergo and len(ks) > 1:
        cfg["bob"]["masked_slots"] = {str(li): list(range(len(keep[li]), K)) for li in moe if len(keep[li]) < K}
    json.dump(cfg, open(os.path.join(args.dst, "config.json"), "w"), indent=2)
    json.dump({"name": args.name, "experts": K, "layers": keep}, open(os.path.join(args.dst, "bob-keep.json"), "w"))
    if len(ks) > 1: print(f"{args.name}: layers keep {min(ks)} to {K} experts; spare slots are zeros, masked in the router")
    print(f"{args.name}: kept {K}/{n_experts} experts in {n_layers} layers ({cut} expert tensors cut or dropped), {total / 1e9:.1f} GB in {len(out_files)} files -> {args.dst}")

if __name__ == "__main__":
    main()
