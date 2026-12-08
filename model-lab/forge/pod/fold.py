#!/usr/bin/env python3
"""Fold instead of drop (expert merging), on the card. Run after prune.py on the same rung:
  fold.py --src <uncut model dir> --cut <dir prune.py wrote> [--counts name=file,... | --counts file] [--device cuda]

prune.py keeps some experts and drops the rest. This goes back for the dropped ones and blends each into the kept expert
most like it, in place in the cut model, before the heal:
  1. Which kept expert: the one whose router row points the most alike (cosine), layer by layer.
  2. Line the neurons up: each neuron of the folded expert is matched to the most alike neuron of the kept one (greedy,
     the most alike pair first, on a sample of 128 of its in weights and 128 of its out weights).
  3. Blend: a weighted average, each expert weighing what it's used. Several count files weigh the same (their shares
     are summed, as keep.py does). The router row is blended the same way. With no counts the kept expert weighs half.
The same rule as the Lab's src/lab-fold.js, so a fold here and a fold at home agree. Needs the experts as one tensor per
layer (gate_up_proj [experts, 2*neurons, width], down_proj [experts, width, neurons], gate.weight [experts, width]).

Ergo (Lightsmith, 7 Dec 2026; layout in ergo.py): the same three steps on its own layout (up [experts, width, neurons],
down [experts, neurons, width], no gate part, a norm scale per expert, the router expert last). The norm scale and the
router column are blended like the weights; the router bias stays the kept expert's own. With --similar <counts>.similar.pt
(count.py --similar) step 1 picks the kept expert whose OUTPUT is most alike instead of the router row. Spare slots of a
masked cut (prune.py --mask) are left as they are.
"""
import argparse, json, os, re
import torch
from safetensors import safe_open
from safetensors.torch import load_file, save_file

SAMPLE = 128
NAME = re.compile(r"^(model\.language_model\.layers\.(\d+)\.mlp\.)(experts\.gate_up_proj|experts\.down_proj|gate\.weight)$")


def sample_idx(n):
    s = min(n, SAMPLE)
    return torch.tensor([(i * n) // s for i in range(s)])


def targets(rows, kept):
    """dropped expert -> the kept expert with the most alike router row."""
    r = torch.nn.functional.normalize(rows.float(), dim=-1)
    keptset = set(kept); kt = torch.tensor(kept)
    out = {}
    for d in range(rows.shape[0]):
        if d in keptset: continue
        out[d] = kept[int(torch.argmax(r[kt] @ r[d]))]  # argmax takes the first of equals, as the Lab does
    return out


def features(gate, down, hs):
    """One unit-length row per neuron: a sample of what it reads (gate row) and what it writes (down column)."""
    f = torch.cat([gate[:, hs], down[hs, :].t()], dim=1).float()
    return f / f.norm(dim=1, keepdim=True).clamp_min(1e-30)


def align(ft, fd):
    """perm[slot of the kept expert] = neuron of the folded one. Greedy: the most alike pair first, each used once."""
    I = ft.shape[0]
    sim = (ft @ fd.t()).clone()
    perm = torch.full((I,), -1, dtype=torch.long)
    for _ in range(I):
        flat = int(torch.argmax(sim)); a, b = flat // I, flat % I
        perm[a] = b; sim[a, :] = -float("inf"); sim[:, b] = -float("inf")
    return perm


def weights(members, use):
    if use is None:
        return [1.0] if len(members) == 1 else [0.5] + [0.5 / (len(members) - 1)] * (len(members) - 1)
    w = [max(0.0, float(use[e])) for e in members]; s = sum(w)
    return [x / s for x in w] if s > 0 else [1.0] + [0.0] * (len(members) - 1)


def use_table(spec, n_layers, E, key="layers"):
    """Per layer, how much each expert is used: every count file weighs the same (shares summed). key "mass": how much
    each expert does (REAP mass, count.py --reap), Models' Ergo rule (8 Dec 2026)."""
    if not spec: return None
    files = [p.split("=", 1)[-1] for p in spec.split(",") if p]
    out = [[0.0] * E for _ in range(n_layers)]; seen = [False] * n_layers
    for f in files:
        c = json.load(open(f))
        assert c["experts"] == E, f"{f}: counted for {c['experts']} experts, the model has {E}"
        if key not in c: raise SystemExit(f"{f}: no {key} in the counts (count it again with --reap to weigh by mass)")
        for li, row in enumerate(c[key][:n_layers]):
            if not row: continue
            t = sum(row) or 1; seen[li] = True
            for e, v in enumerate(row): out[li][e] += v / t
    return [r if ok else None for r, ok in zip(out, seen)]


def fold_layer(gu, dn, rt, kept, use, device="cpu"):
    """gu [E, 2I, H], dn [E, H, I], rt [E, H] (full, uncut). Returns the folded (gu, dn, rt) for the kept experts, and how many were folded."""
    E, H = rt.shape; I = dn.shape[2]
    hs = sample_idx(H)
    tg = targets(rt, kept)
    groups = {t: [t] for t in kept}
    for d, t in tg.items(): groups[t].append(d)
    out_gu, out_dn, out_rt = [], [], []
    for t in kept:
        members = groups[t]; w = weights(members, use)
        if len(members) == 1 or all(x == 0 for x in w[1:]):
            out_gu.append(gu[t]); out_dn.append(dn[t]); out_rt.append(rt[t]); continue
        ft = features(gu[t, :I].to(device), dn[t].to(device), hs)
        a_gu = torch.zeros(gu[t].shape, dtype=torch.float32, device=device); a_dn = torch.zeros(dn[t].shape, dtype=torch.float32, device=device); a_rt = torch.zeros(H, dtype=torch.float32, device=device)
        for i, (e, x) in enumerate(zip(members, w)):
            if x == 0: continue
            g, d = gu[e].to(device).float(), dn[e].to(device).float()
            if i:
                p = align(ft, features(g[:I], d, hs)).to(device)
                g = torch.cat([g[:I][p], g[I:][p]], dim=0); d = d[:, p]
            a_gu += x * g; a_dn += x * d; a_rt += x * rt[e].to(device).float()
        out_gu.append(a_gu.to(gu.dtype).cpu()); out_dn.append(a_dn.to(dn.dtype).cpu()); out_rt.append(a_rt.to(rt.dtype).cpu())
    return torch.stack(out_gu), torch.stack(out_dn), torch.stack(out_rt), len(tg)


ERGO_PARTS = ("up_proj", "down_proj", "expert_output_norm.scale", "gate_kernel", "router_bias")


def ergo_targets(rows, kept, sim, min_sim=None, max_folds=None):
    """dropped expert -> kept expert: the most alike output when the similarity table is there, else the router row.
    Models' merge rule (8 Dec 2026), with the table: a dropped expert folds only into a kept one at least `min_sim` alike,
    a kept expert takes at most `max_folds`; the most alike pairs are settled first and a dropped expert whose best is
    full goes to its next best above the line, else it is a plain cut (left out of the result)."""
    if sim is None: return targets(rows, kept)
    keptset = set(kept); kt = torch.tensor(kept); out = {}
    dropped = [d for d in range(rows.shape[0]) if d not in keptset]
    if min_sim is None and max_folds is None:
        for d in dropped: out[d] = kept[int(torch.argmax(sim[d].float()[kt]))]
        return out
    pairs = sorted(((float(sim[d, k]), d, k) for d in dropped for k in kept), key=lambda x: (-x[0], x[1], x[2]))
    room = {k: max_folds if max_folds else len(dropped) for k in kept}
    for s, d, k in pairs:
        if min_sim is not None and s < min_sim: break
        if d in out or room[k] <= 0: continue
        out[d] = k; room[k] -= 1
    return out


def fold_ergo_layer(up, dn, nrm, gk, bias, kept, use, sim=None, device="cpu", min_sim=None, max_folds=None, groups_out=None):
    """Ergo, uncut: up [E, H, I], dn [E, I, H], nrm [E, H], gk [H, E], bias [E]. Returns the folded tensors for the kept
    experts in the kept order (up, dn, nrm [K, ...], gk [H, K], bias [K]) and how many were folded."""
    E, H, I = up.shape
    rt = gk.t()
    hs = sample_idx(H)
    tg = ergo_targets(rt, kept, sim, min_sim, max_folds)
    groups = {t: [t] for t in kept}
    for d, t in sorted(tg.items()): groups[t].append(d)
    if groups_out is not None:
        groups_out.extend({"kept": t, "folded": [{"expert": d, "similarity": round(float(sim[d, t]), 4) if sim is not None else None} for d in m[1:]]} for t, m in groups.items() if len(m) > 1)
    def feat(u, d):
        f = torch.cat([u[hs, :].t(), d[:, hs]], dim=1).float()  # one row per neuron: what it reads, what it writes
        return f / f.norm(dim=1, keepdim=True).clamp_min(1e-30)
    o_up, o_dn, o_nrm, o_rt = [], [], [], []
    for t in kept:
        members = groups[t]; w = weights(members, use)
        if len(members) == 1 or all(x == 0 for x in w[1:]):
            o_up.append(up[t]); o_dn.append(dn[t]); o_nrm.append(nrm[t]); o_rt.append(rt[t]); continue
        ft = feat(up[t].to(device), dn[t].to(device))
        a_up = torch.zeros(up[t].shape, dtype=torch.float32, device=device); a_dn = torch.zeros(dn[t].shape, dtype=torch.float32, device=device)
        a_n = torch.zeros(H, dtype=torch.float32, device=device); a_r = torch.zeros(H, dtype=torch.float32, device=device)
        for i, (e, x) in enumerate(zip(members, w)):
            if x == 0: continue
            u, d = up[e].to(device).float(), dn[e].to(device).float()
            if i:
                p = align(ft, feat(u, d)).to(device)
                u = u[:, p]; d = d[p, :]
            a_up += x * u; a_dn += x * d; a_n += x * nrm[e].to(device).float(); a_r += x * rt[e].to(device).float()
        o_up.append(a_up.to(up.dtype).cpu()); o_dn.append(a_dn.to(dn.dtype).cpu()); o_nrm.append(a_n.to(nrm.dtype).cpu()); o_rt.append(a_r.to(gk.dtype).cpu())
    return torch.stack(o_up), torch.stack(o_dn), torch.stack(o_nrm), torch.stack(o_rt).t().contiguous(), bias[torch.tensor(kept)].clone(), len(tg)


def main_ergo(a, keep, cfg):
    E = cfg["num_experts"]
    use = use_table(a.counts, len(keep), E, key="mass" if a.weigh == "mass" else "layers")
    sims = torch.load(a.similar)["layers"] if a.similar else None
    def index(d):
        p = os.path.join(d, "model.safetensors.index.json")
        if os.path.exists(p): return json.load(open(p))["weight_map"]
        with safe_open(os.path.join(d, "model.safetensors"), "pt") as f: return {k: "model.safetensors" for k in f.keys()}
    src_map, cut_map = index(a.src), index(a.cut)
    def src_tensor(name):
        with safe_open(os.path.join(a.src, src_map[name]), "pt") as f: return f.get_tensor(name)
    import ergo as ERGO
    layers = [li for li in ERGO.moe_layers(cfg) if f"layers.{li}.feed_forward.up_proj" in src_map]
    if not layers: raise SystemExit("fold: no Ergo expert tensors in BF16 here (an MXFP4 release can be cut, not folded: fold the BF16 release)")
    by_shard = {}
    for li in layers:
        for part in ERGO_PARTS:
            n = f"layers.{li}.feed_forward.{part}"; by_shard.setdefault(cut_map[n], []).append(n)
    done, folded, left, report = {}, 0, {li: len(ERGO_PARTS) for li in layers}, []
    def layer(li):
        nonlocal folded
        if li not in done:
            pre = f"layers.{li}.feed_forward."
            kept = [int(e) for e in keep[li]]  # the cut's own slot order (prune.py keeps them sorted)
            grp = []
            got = fold_ergo_layer(*(src_tensor(pre + p) for p in ERGO_PARTS), kept, use[li] if use else None, sims[li] if sims else None, a.device,
                                  a.min_similar if sims else None, a.max_folds or None, grp)
            report.append({"layer": li, "groups": grp})
            done[li] = dict(zip((pre + p for p in ERGO_PARTS), got[:5])); folded += got[5]
            print(f"fold: layer {li}: {got[5]} experts folded into {len(kept)}", flush=True)
        return done[li]
    for shard, names in sorted(by_shard.items()):
        p = os.path.join(a.cut, shard)
        tensors = load_file(p)
        for n in names:
            new = layer(int(n.split(".")[1]))[n]; old = tensors[n]
            k = new.shape[-1] if n.endswith("gate_kernel") else new.shape[0]
            # a masked cut (prune.py --mask) has spare slots after the kept ones: they stay as prune.py left them
            if n.endswith("gate_kernel"): old[:, :k] = new
            else: old[:k] = new
            tensors[n] = old; left[int(n.split(".")[1])] -= 1
        save_file(tensors, p + ".part", metadata={"format": "pt"}); os.replace(p + ".part", p)
        for li in [k for k in done if left[k] == 0]: done.pop(li)  # a layer's result leaves memory once all its parts are written
    if a.report:  # who folded into whom, and how alike: for a person to check (Models' rule 6)
        json.dump({"min_similar": a.min_similar if sims else None, "max_folds": a.max_folds or None, "weighed_by": a.weigh if use else "half", "layers": report}, open(a.report, "w"), indent=1)
    c = json.load(open(os.path.join(a.cut, "config.json"))); c.setdefault("bob", {})["folded"] = {"experts": folded, "weighed_by": (a.weigh if use else "half"), "matched_by": "output" if sims else "router"}
    json.dump(c, open(os.path.join(a.cut, "config.json"), "w"), indent=2)
    print(f"fold: {folded} experts folded in over {len(layers)} layers ({'weighed by use' if use else 'no counts: the kept expert weighs half'}, matched by {'output' if sims else 'router'}) -> {a.cut}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--src", required=True); ap.add_argument("--cut", required=True); ap.add_argument("--counts", default=""); ap.add_argument("--device", default="cuda" if torch.cuda.is_available() else "cpu")
    ap.add_argument("--similar", default="", help="Ergo: count.py's <counts>.similar.pt, to match by output instead of router row")
    ap.add_argument("--min-similar", type=float, default=None, help="Ergo with --similar: fold only at least this alike, else a plain cut (Models: 0.60)")
    ap.add_argument("--max-folds", type=int, default=0, help="Ergo with --similar: at most this many experts folded into one kept expert (Models: 3)")
    ap.add_argument("--weigh", default="counts", choices=["counts", "mass"], help="blend by picks (counts) or by REAP mass (Models' Ergo rule)")
    ap.add_argument("--report", default="", help="Ergo: write the groups (layer, kept, folded in, similarity) here")
    a = ap.parse_args()
    import family as FAM  # 14 Nov 2026: GPT-OSS heals and cuts, but this step still knows Qwen's weight names only
    if FAM.family(a.src) == FAM.ERGO:
        return main_ergo(a, json.load(open(os.path.join(a.cut, "bob-keep.json")))["layers"], FAM.read_config(a.src))
    if FAM.family(a.src) != FAM.QWEN: raise SystemExit(f"fold.py: {FAM.family(a.src)} brains are not supported yet (fold knows Qwen weight names only)")
    keep = json.load(open(os.path.join(a.cut, "bob-keep.json")))["layers"]
    cfg = json.load(open(os.path.join(a.src, "config.json"))); tc = cfg.get("text_config", cfg); E = tc["num_experts"]
    use = use_table(a.counts, len(keep), E)
    def index(d):
        p = os.path.join(d, "model.safetensors.index.json")
        if os.path.exists(p): return json.load(open(p))["weight_map"]
        with safe_open(os.path.join(d, "model.safetensors"), "pt") as f: return {k: "model.safetensors" for k in f.keys()}
    src_map, cut_map = index(a.src), index(a.cut)
    layers = sorted({int(m.group(2)) for m in map(NAME.match, src_map) if m})
    if not layers: raise SystemExit("fold: this model doesn't keep its experts as one tensor per layer, so there is nothing here to fold. Cut it without \"fold\".")
    def src_tensor(name):
        with safe_open(os.path.join(a.src, src_map[name]), "pt") as f: return f.get_tensor(name)
    by_shard = {}
    for li in layers:
        for part in ("experts.gate_up_proj", "experts.down_proj", "gate.weight"):
            n = f"model.language_model.layers.{li}.mlp.{part}"; by_shard.setdefault(cut_map[n], []).append(n)
    done, folded = {}, 0
    def layer(li):
        nonlocal folded
        if li not in done:
            pre = f"model.language_model.layers.{li}.mlp."
            kept = sorted(int(e) for e in keep[li])
            gu, dn, rt, n = fold_layer(src_tensor(pre + "experts.gate_up_proj"), src_tensor(pre + "experts.down_proj"), src_tensor(pre + "gate.weight"), kept, use[li] if use else None, a.device)
            done[li] = {pre + "experts.gate_up_proj": gu, pre + "experts.down_proj": dn, pre + "gate.weight": rt}; folded += n
            print(f"fold: layer {li}: {n} experts folded into {len(kept)}", flush=True)
        return done[li]
    for shard, names in sorted(by_shard.items()):
        p = os.path.join(a.cut, shard)
        tensors = load_file(p)
        for n in names:
            new = layer(int(NAME.match(n).group(2)))[n]
            assert tuple(new.shape) == tuple(tensors[n].shape), f"{n}: folded shape {tuple(new.shape)} is not the cut's {tuple(tensors[n].shape)}"
            tensors[n] = new
        save_file(tensors, p + ".part", metadata={"format": "pt"}); os.replace(p + ".part", p)
        for li in [k for k in done if all(x not in by_shard_left(by_shard, shard) for x in done[k])]: done.pop(li)
    c = json.load(open(os.path.join(a.cut, "config.json"))); c.setdefault("bob", {})["folded"] = {"experts": folded, "weighed_by": "use" if use else "half"}
    json.dump(c, open(os.path.join(a.cut, "config.json"), "w"), indent=2)
    print(f"fold: {folded} experts folded in over {len(layers)} layers ({'weighed by use' if use else 'no counts: the kept expert weighs half'}) -> {a.cut}")


def by_shard_left(by_shard, upto):
    """Tensor names in shards after `upto` (a layer's result is dropped from memory once none of its parts are left)."""
    return {n for s, names in by_shard.items() if s > upto for n in names}


if __name__ == "__main__":
    main()
