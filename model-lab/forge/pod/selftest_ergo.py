#!/usr/bin/env python3
"""Dry run of the Forge's Ergo steps on a made-up tiny Ergo (a few MB, CPU, under a minute). Nothing is downloaded.
Lightsmith, 7 Dec 2026. Needs transformers 5.27 or later (its own ErgoForCausalLM class).

  python3 selftest_ergo.py [--keep <dir>]   (--keep leaves the tiny models there to look at)

The rule it leans on: with Ergo's router, an expert masked in the router (ergo.MASK) is never picked and the words'
weights don't change, so a model with experts cut out must answer EXACTLY as the uncut model with those experts masked.
Checks, each step run as its own process where run.sh runs it that way:
  family.py   Ergo is found from config.json; the layers, router and expert count come out right.
  reap.py     picks are counted, the REAP mass matches a hand sum, and output similarity is 1 on the diagonal,
              symmetric, and 1 for an expert and its exact copy.
  prune.py    a plain cut, a 0-bit cut with uneven layers (--mask) and a mask-only copy (--mask-only) all answer as the
              uncut model with the same experts masked; spare slots are zeros and masked.
  fold.py     an expert merged with its exact copy (matched by output, --similar) comes out unchanged; the router
              column is cut by column; the cut still loads.
  lora.py     the LoRA'd Ergo answers as the stock one before training (slow and fast expert paths), one step lowers
              the loss, masked experts are never picked while training, and folding the LoRA in gives the LoRA'd answer;
              the saved model loads back with the same answer.
  Models' numbers (8 Dec 2026): the merge rule (min similarity, max folds, report), edge layers kept whole, counting
              in equal chunks of lessons and neutral text, and the 4-bit frozen experts: pack round trip, load from
              the files without BF16 experts, same answer as the stock model with 4-bit experts, LoRA ranks, a step
              lowers the loss, saved as the original BF16 experts plus the LoRA change, mask kept.
It proves the code runs and the maths is right, not that a cut or a heal helps: that is the held-out test on the real model.
"""
import argparse, json, os, shutil, subprocess, sys, tempfile
import torch

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
FAILS = []


def check(name, ok, extra=""):
    print(f"{'PASS' if ok else 'FAIL'} {name}{(' ' + extra) if extra else ''}", flush=True)
    if not ok: FAILS.append(name)


def run(*args):
    r = subprocess.run([sys.executable, *args], cwd=HERE, capture_output=True, text=True)
    if r.returncode: print(r.stdout[-2000:], r.stderr[-3000:])
    return r.returncode == 0, r.stdout


def tiny(d, E=16, copy=(5, 3)):
    """A tiny Ergo: 4 layers (1 dense, 3 MoE), 16 experts, 2 per word. Expert copy[0] is an exact copy of copy[1]
    (weights, norm scale, router row and bias)."""
    from transformers import ErgoConfig, ErgoForCausalLM
    cfg = ErgoConfig(vocab_size=256, hidden_size=64, num_hidden_layers=4, num_attention_heads=4, num_key_value_heads=2,
                     first_dense_intermediate_size=128, num_dense_blocks=1, moe_intermediate_size=32, shared_intermediate_size=64,
                     num_experts=E, num_experts_per_tok=2, max_position_embeddings=256, sliding_window=8, global_attention_every_n_layers=2)
    torch.manual_seed(0)
    m = ErgoForCausalLM(cfg).eval()
    with torch.no_grad():
        for p in m.parameters():
            if p.dim() >= 2 and p.abs().sum() == 0: p.normal_(0, 0.05)  # random init leaves some at zero; make the experts differ
        for l in m.model.layers[1:]:
            ex, g = l.mlp.experts, l.mlp.gate
            ex.post_expert_norm.weight.uniform_(0.5, 1.5)
            g.e_score_correction_bias.normal_(0, 0.01)
            a, b = copy
            ex.up_proj[a] = ex.up_proj[b]; ex.down_proj[a] = ex.down_proj[b]; ex.post_expert_norm.weight[a] = ex.post_expert_norm.weight[b]
            g.linear.weight[a] = g.linear.weight[b]; g.e_score_correction_bias[a] = g.e_score_correction_bias[b]
    m.save_pretrained(d)
    return m


def logits(m, ids):
    with torch.no_grad(): return m(input_ids=ids).logits.float()


def masked_copy(src, masked):
    import ergo as ERGO
    from transformers import ErgoForCausalLM
    m = ErgoForCausalLM.from_pretrained(src).eval()
    ERGO.mask_experts(m, masked)
    return m


def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--keep", default=None); a = ap.parse_args()
    root = a.keep or tempfile.mkdtemp(prefix="ergo-selftest-")
    os.makedirs(root, exist_ok=True)
    import family as FAM, ergo as ERGO, reap as R, lora as L
    from transformers import ErgoForCausalLM
    src = os.path.join(root, "tiny"); E = 16
    m = tiny(src, E)
    ids = torch.randint(0, 256, (1, 24), generator=torch.Generator().manual_seed(1))

    # family.py
    check("family: Ergo found", FAM.family(src) == FAM.ERGO)
    m2 = FAM.load(src, "cpu").eval()
    check("family: loads, layers, router, experts", len(FAM.layers(m2)) == 4 and FAM.router(FAM.layers(m2)[1].mlp) is not None and FAM.num_experts(m2.config) == E)
    check("family: dense first layer has no router", FAM.router(FAM.layers(m2)[0].mlp) is None)

    # reap.py: counts, REAP mass, output similarity
    sc = R.Scorer(FAM.layers(m2), E, "cpu", score=True, similar=64)
    big = torch.randint(0, 256, (2, 40), generator=torch.Generator().manual_seed(2))
    with torch.no_grad(): m2(input_ids=big)
    counts, mass = sc.count_rows(), sc.mass_rows()
    check("reap: picks counted on the MoE layers only", counts[0] is None and all(sum(c) == 2 * 40 * 2 for c in counts[1:]))
    check("reap: REAP mass recorded for Ergo experts", mass is not None and all(sum(x) > 0 for x in mass[1:]))
    # hand sum of the mass for one layer: run the router and the experts directly
    lay = FAM.layers(m)[1]; captured = {}  # the float32 model, so the hand sum and the scorer round alike
    h = lay.mlp.experts.register_forward_pre_hook(lambda mod, args: captured.setdefault("x", args))
    with torch.no_grad(): m(input_ids=big[:1])
    h.remove()
    x, idx, w = captured["x"]; hand = torch.zeros(E, dtype=torch.float64)
    with torch.no_grad():
        for t in range(x.shape[0]):
            for j in range(idx.shape[1]):
                e = int(idx[t, j]); hand[e] += float(ERGO.expert_out(lay.mlp.experts, e, x[t:t + 1]).norm()) * float(w[t, j])
    sc2 = R.Scorer(FAM.layers(m), E, "cpu", score=True)
    with torch.no_grad(): m(input_ids=big[:1])
    check("reap: mass matches the hand sum", torch.allclose(torch.tensor(sc2.mass_rows()[1], dtype=torch.float64), hand, rtol=1e-3, atol=1e-5))
    for hk in sc.hooks + sc2.hooks: hk.remove()
    sims = sc.similar_rows()
    s1 = sims[1]
    check("similarity: [E, E], 1 on the diagonal, symmetric", s1.shape == (E, E) and torch.allclose(s1.diagonal(), torch.ones(E), atol=1e-4) and torch.allclose(s1, s1.t(), atol=1e-5))
    check("similarity: an exact copy is 1", abs(float(s1[5, 3]) - 1) < 1e-4)
    nb = ERGO.neighbours(s1)
    check("similarity: an expert's nearest is its copy", nb[5][0][0] == 3 and nb[3][0][0] == 5)
    counts_file = os.path.join(root, "counts.json")
    json.dump({"experts": E, "layers": counts, "mass": mass}, open(counts_file, "w"))
    torch.save({"experts": E, "layers": [x.half() if x is not None else None for x in sims]}, counts_file + ".similar.pt")

    # prune.py: plain cut, 0-bit cut with uneven layers, mask-only. Expert 5 (the copy) is dropped everywhere.
    keep8 = [None] + [[e for e in range(E) if e != 5][:8] for _ in range(3)]
    kf = os.path.join(root, "keep8.json"); json.dump({"layers": keep8}, open(kf, "w"))
    masked = {li: [e for e in range(E) if e not in keep8[li]] for li in (1, 2, 3)}
    want = logits(masked_copy(src, masked), ids)
    ok, out = run("prune.py", "--src", src, "--dst", os.path.join(root, "cut8"), "--keep-file", kf, "--name", "cut8")
    cut8 = ErgoForCausalLM.from_pretrained(os.path.join(root, "cut8")).eval() if ok else None
    check("prune: plain cut runs and loads with 8 experts", ok and cut8.config.num_experts == 8)
    check("prune: the cut answers as the uncut model with those experts masked", ok and torch.allclose(logits(cut8, ids), want, atol=1e-5))
    bad = os.path.join(root, "uneven-bad.json"); json.dump({"layers": [None, list(range(8)), list(range(6)), list(range(4))]}, open(bad, "w"))
    check("prune: different numbers per layer refused without --mask", not run("prune.py", "--src", src, "--dst", os.path.join(root, "bad"), "--keep-file", bad, "--name", "x")[0])
    uneven = [None, list(range(8)), [0, 2, 4, 6, 8, 10], [1, 3, 7, 9]]
    uf = os.path.join(root, "uneven.json"); json.dump({"layers": uneven}, open(uf, "w"))
    ok, out = run("prune.py", "--src", src, "--dst", os.path.join(root, "cutmask"), "--keep-file", uf, "--name", "cutmask", "--mask")
    cm = ErgoForCausalLM.from_pretrained(os.path.join(root, "cutmask")).eval() if ok else None
    want_u = logits(masked_copy(src, {li: [e for e in range(E) if e not in uneven[li]] for li in (1, 2, 3)}), ids)
    check("prune --mask: 0-bit cut with 8, 6 and 4 experts kept loads with 8 slots", ok and cm.config.num_experts == 8)
    check("prune --mask: answers as the uncut model with the same experts masked", ok and torch.allclose(logits(cm, ids), want_u, atol=1e-5))
    if ok:
        l3 = cm.model.layers[3].mlp
        check("prune --mask: spare slots are zeros and masked", bool((l3.gate.e_score_correction_bias[4:] == ERGO.MASK).all()) and float(l3.experts.up_proj[4:].abs().sum()) == 0 and float(l3.gate.linear.weight[4:].abs().sum()) == 0)
    ok, out = run("prune.py", "--src", src, "--dst", os.path.join(root, "maskonly"), "--keep-file", uf, "--name", "maskonly", "--mask-only")
    mo = ErgoForCausalLM.from_pretrained(os.path.join(root, "maskonly")).eval() if ok else None
    check("prune --mask-only: every expert stays, the cut ones masked", ok and mo.config.num_experts == E and torch.allclose(logits(mo, ids), want_u, atol=1e-5))

    # fold.py: expert 5 (an exact copy of 3) is the only one dropped; matched by output it folds into 3, which comes out
    # unchanged (the mean of two equal experts), so the folded cut equals the plain cut
    keep15 = [None] + [[e for e in range(E) if e != 5] for _ in range(3)]
    kf15 = os.path.join(root, "keep15.json"); json.dump({"layers": keep15}, open(kf15, "w"))
    ok, out = run("prune.py", "--src", src, "--dst", os.path.join(root, "cut15"), "--keep-file", kf15, "--name", "cut15")
    ok, out = run("prune.py", "--src", src, "--dst", os.path.join(root, "fold8"), "--keep-file", kf15, "--name", "fold15")
    ok2, out2 = run("fold.py", "--src", src, "--cut", os.path.join(root, "fold8"), "--counts", counts_file, "--similar", counts_file + ".similar.pt", "--device", "cpu")
    check("fold: runs on Ergo, matched by output, the copy folds into its original", ok and ok2 and "matched by output" in out2)
    if ok and ok2:
        f8 = ErgoForCausalLM.from_pretrained(os.path.join(root, "fold8")).eval()
        p8 = ErgoForCausalLM.from_pretrained(os.path.join(root, "cut15")).eval()
        k3 = keep15[1].index(3)
        same = all(torch.allclose(f8.model.layers[li].mlp.experts.up_proj[k3], p8.model.layers[li].mlp.experts.up_proj[k3], atol=1e-6) and
                   torch.allclose(f8.model.layers[li].mlp.experts.post_expert_norm.weight[k3], p8.model.layers[li].mlp.experts.post_expert_norm.weight[k3], atol=1e-6) for li in (1, 2, 3))
        check("fold: an expert merged with its exact copy is unchanged", same)
        check("fold: the folded cut answers as the plain cut", torch.allclose(logits(f8, ids), logits(p8, ids), atol=1e-5))
        cfg = json.load(open(os.path.join(root, "fold8", "config.json")))
        check("fold: the cut records what was folded", cfg["bob"]["folded"]["matched_by"] == "output" and cfg["bob"]["folded"]["experts"] > 0)

    # lora.py on the masked 0-bit cut: same answer before training, a step helps, the mask holds, folding in agrees
    for gmm in (False, True):
        base = ErgoForCausalLM.from_pretrained(os.path.join(root, "cutmask")).eval()
        stock = logits(base, ids)
        orig = L._gmm_ok
        if not gmm: L._gmm_ok = lambda device="cuda": False
        params = L.attach(base, r=8, experts="lora", router=True, r_experts=8)
        L._gmm_ok = orig
        lo = logits(base, ids)
        path = "fast" if any(getattr(l.mlp.experts, "lora", None) is not None and l.mlp.experts.lora.use_gmm for l in base.model.layers[1:]) else "slow"
        check(f"lora ({path} expert path): the LoRA'd Ergo answers as the stock one", torch.allclose(lo, stock, atol=1e-4))
    check("lora: every expert has its LoRA, the shared expert and attention too", all(hasattr(l.mlp.experts, "lora") for l in base.model.layers[1:]) and isinstance(base.model.layers[1].mlp.shared_experts.up_proj, L.LinearLoRA) and isinstance(base.model.layers[1].self_attn.qkv_proj, L.LinearLoRA))
    check("lora: one router tensor per MoE layer trains", len(L.router_params(base)) == L.router_count_expected(base) == 3)
    opt = torch.optim.AdamW(params, lr=1e-2); base.train()
    tgt = torch.randint(0, 256, (1, 24), generator=torch.Generator().manual_seed(3))
    def loss(): return torch.nn.functional.cross_entropy(base(input_ids=ids).logits[0].float(), tgt[0])
    L.ROUTES["on"] = True; L.ROUTES["picks"] = []
    l0 = loss(); l0.backward(); opt.step(); opt.zero_grad()
    l1 = loss()
    picks = L.ROUTES["picks"]; L.ROUTES["on"] = False
    check("lora: one step lowers the loss", float(l1) < float(l0), f"({float(l0):.4f} -> {float(l1):.4f})")
    mask_ok = all(int(p.max()) < k for p, k in zip(picks[:3], (8, 6, 4)))
    check("lora: masked slots are never picked while training", len(picks) >= 3 and mask_ok)
    base.eval(); before = logits(base, ids)
    L.merge_all(base); after = logits(base, ids)
    check("lora: folding the LoRA in gives the LoRA'd answer", torch.allclose(before, after, atol=1e-3))
    sv = os.path.join(root, "healed"); base.save_pretrained(sv)
    back = ErgoForCausalLM.from_pretrained(sv).eval()
    check("lora: the healed model saves and loads back the same", torch.allclose(logits(back, ids), after, atol=1e-4))
    check("lora: the mask is still there after the heal", bool((back.model.layers[3].mlp.gate.e_score_correction_bias[4:] == ERGO.MASK).all()))

    # Models' merge rule (8 Dec 2026): fold only at similarity >= min, at most max per kept expert, report the groups
    import fold as FOLD
    simt = torch.eye(6); simt[4, 0] = simt[0, 4] = 0.9; simt[5, 0] = simt[0, 5] = 0.8; simt[3, 0] = simt[0, 3] = 0.7; simt[3, 1] = simt[1, 3] = 0.65
    tg = FOLD.ergo_targets(torch.zeros(6, 4), [0, 1, 2], simt, min_sim=0.6, max_folds=2)
    check("fold rule: the most alike fold first, a full expert sends the next to its next best", tg == {4: 0, 5: 0, 3: 1}, str(tg))
    tg = FOLD.ergo_targets(torch.zeros(6, 4), [0, 1, 2], simt, min_sim=0.75, max_folds=3)
    check("fold rule: below the line it is a plain cut", tg == {4: 0, 5: 0}, str(tg))
    rep = os.path.join(root, "groups.json")
    ok, out = run("prune.py", "--src", src, "--dst", os.path.join(root, "foldr"), "--keep-file", kf15, "--name", "foldr")
    ok2, out2 = run("fold.py", "--src", src, "--cut", os.path.join(root, "foldr"), "--counts", counts_file, "--similar", counts_file + ".similar.pt",
                    "--min-similar", "0.6", "--max-folds", "3", "--weigh", "mass", "--report", rep, "--device", "cpu")
    r = json.load(open(rep)) if ok and ok2 and os.path.exists(rep) else {}
    check("fold rule: report lists layer, kept, folded in and similarity", ok and ok2 and len(r.get("layers", [])) == 3 and r["weighed_by"] == "mass" and
          all(g["kept"] == 3 and g["folded"][0]["expert"] == 5 and g["folded"][0]["similarity"] > 0.99 for l in r["layers"] for g in l["groups"]))

    # prune --whole-layers: the named layers keep every expert; the rest are cut, masked
    ok, out = run("prune.py", "--src", src, "--dst", os.path.join(root, "whole"), "--keep-file", uf, "--name", "whole", "--mask", "--whole-layers", "2")
    wm = ErgoForCausalLM.from_pretrained(os.path.join(root, "whole")).eval() if ok else None
    want_w = logits(masked_copy(src, {li: [e for e in range(E) if e not in uneven[li]] for li in (1, 3)}), ids)
    check("prune --whole-layers: layer 2 keeps all 16, the cut answers as the uncut model with the rest masked",
          ok and wm.config.num_experts == E and torch.allclose(logits(wm, ids), want_w, atol=1e-5) and bool((wm.model.layers[2].mlp.gate.e_score_correction_bias > ERGO.MASK / 2).all()))
    # Models, 8 Dec: the edge layers keep the plan's highest count, their own list plus the best others by score
    ok, out = run("prune.py", "--src", src, "--dst", os.path.join(root, "edge"), "--keep-file", uf, "--name", "edge", "--mask", "--whole-layers", "3", "--edge-keep", "8", "--counts", counts_file)
    em = ErgoForCausalLM.from_pretrained(os.path.join(root, "edge")).eval() if ok else None
    ek = json.load(open(os.path.join(root, "edge", "bob-keep.json")))["layers"] if ok else []
    best = sorted(range(E), key=lambda e: (-counts[3][e], e))
    extra = [e for e in best if e not in uneven[3]][:4]
    check("prune --edge-keep: an edge layer keeps its own 4 plus the 4 most picked others, 8 slots in all",
          ok and sorted(ek[3]) == sorted(uneven[3] + extra) and em.config.num_experts == 8 and ek[2] == uneven[2])
    check("prune --edge-keep: needs --counts", not run("prune.py", "--src", src, "--dst", os.path.join(root, "ebad"), "--keep-file", uf, "--name", "x", "--mask", "--whole-layers", "3", "--edge-keep", "8")[0])
    check("prune --whole-layers: refused without --mask", not run("prune.py", "--src", src, "--dst", os.path.join(root, "wbad"), "--keep-file", uf, "--name", "x", "--whole-layers", "2")[0])

    # count.py chunked counting text: lessons and neutral text packed into equal chunks, in the asked share
    import count as COUNT
    rows = [{"id": f"l{i}", "ids": list(range(30))} for i in range(10)] + [{"id": f"g:{i}", "ids": list(range(25))} for i in range(10)]
    ch = COUNT.chunked(rows, 10, 50, 0.4)
    check("count: 10 chunks of 50 words, 4 neutral and 6 lessons", len(ch) == 10 and all(len(c["ids"]) == 50 for c in ch) and len(ch) - 6 == 4)
    check("count: short of text says so and gives what there is", len(COUNT.chunked(rows, 100, 50, 0.4)) == 6 + 5)

    # 4-bit frozen experts (Models' fallback heal for wide cuts): pack, LoRA beside them, a step, load from disk, save
    w = torch.randn(64, 40)
    c, sc = ERGO.q4_pack(w); back4 = ERGO.q4_unpack(c, sc, torch.float32)
    check("4-bit: pack and unpack round trip within a step", c.shape == (32, 40) and sc.shape == (1, 40) and float((back4 - w).abs().max()) <= float(sc.float().max()) * 0.51 + 1e-6)
    cmd = os.path.join(root, "cutmask")
    deq = ErgoForCausalLM.from_pretrained(cmd).eval()  # packed from the files' own numbers, as load_4bit does
    with torch.no_grad():  # the stock model with its experts rounded to 4 bits: what the 4-bit one must equal
        for l in deq.model.layers[1:]:
            ex = l.mlp.experts
            for e in range(ex.up_proj.shape[0]):
                ex.up_proj[e] = ERGO.q4_unpack(*ERGO.q4_pack(ex.up_proj[e]), ex.up_proj.dtype)
                ex.down_proj[e] = ERGO.q4_unpack(*ERGO.q4_pack(ex.down_proj[e]), ex.down_proj.dtype)
    want4 = logits(deq, ids)
    m4 = ERGO.load_4bit(cmd, dtype=torch.float32)  # BF16 on the cards; float32 here so the answers can be compared exactly
    check("4-bit: loads from the files without the BF16 experts, masked slots not stored",
          all(l.mlp.experts.up_proj.numel() == 0 for l in m4.model.layers[1:]) and [len(l.mlp.experts.q4.slots) for l in m4.model.layers[1:]] == [8, 6, 4])
    check("4-bit: answers as the stock model with 4-bit experts", torch.allclose(logits(m4, ids), want4, atol=1e-4))
    mb = ERGO.load_4bit(cmd)
    check("4-bit: in BF16 the router stays float32, as it ships", all(l.mlp.gate.linear.weight.dtype == torch.float32 for l in mb.model.layers[1:]) and mb.model.layers[1].self_attn.qkv_proj.weight.dtype == torch.bfloat16)
    del mb
    p4 = L.attach(m4, r=16, experts="lora", router=True, r_experts=8, r_shared=32)
    check("4-bit: the LoRA'd model answers the same before training", torch.allclose(logits(m4, ids), want4, atol=1e-4))
    sh = m4.model.layers[1].mlp.shared_experts.up_proj
    check("4-bit: ranks 16 / shared 32 / experts 8, alpha twice the rank", sh.A.shape[0] == 32 and m4.model.layers[1].self_attn.qkv_proj.A.shape[0] == 16 and
          m4.model.layers[1].mlp.experts.lora.A_u.shape[-1] == 8 and abs(m4.model.layers[1].mlp.experts.lora.scale - 2.0) < 1e-9 and abs(sh.scale - 2.0) < 1e-9)
    check("4-bit: the frozen experts don't train", not any(b.requires_grad for l in m4.model.layers[1:] for b in l.mlp.experts.q4.buffers()))
    opt = torch.optim.AdamW(p4, lr=1e-2); m4.train()
    def loss4(): return torch.nn.functional.cross_entropy(m4(input_ids=ids).logits[0].float(), tgt[0])
    l0 = loss4(); l0.backward(); opt.step(); opt.zero_grad(); l1 = loss4()
    check("4-bit: one step lowers the loss", float(l1) < float(l0), f"({float(l0):.4f} -> {float(l1):.4f})")
    m4.eval(); lora1 = m4.model.layers[1].mlp.experts.lora
    k0 = m4.model.layers[1].mlp.experts.q4.slots[0]
    d_up = ERGO.lora_delta(lora1, "up_proj", k0).clone()
    a4 = logits(m4, ids)
    L.merge_all(m4)
    sv4 = os.path.join(root, "healed4")
    ERGO.save_healed(m4, cmd, sv4)
    h4 = ErgoForCausalLM.from_pretrained(sv4).eval()
    orig = ErgoForCausalLM.from_pretrained(cmd).eval()
    check("4-bit: saved experts are the original BF16 plus the LoRA change", torch.allclose(h4.model.layers[1].mlp.experts.up_proj[k0].float(),
          (orig.model.layers[1].mlp.experts.up_proj[k0].float() + d_up), atol=1e-2) and float(d_up.abs().max()) > 0)
    check("4-bit: the saved model keeps its mask", bool((h4.model.layers[3].mlp.gate.e_score_correction_bias[4:] == ERGO.MASK).all()))
    hb = logits(h4, ids)
    check("4-bit: the saved BF16 model answers close to the healed 4-bit one", float((a4 - hb).abs().max()) < 0.5, f"(max gap {float((a4 - hb).abs().max()):.3f})")
    ok, out = run("heal.py", "--help")
    check("heal: has --experts4, --r-shared, --warmup and --lr-floor", ok and all(x in out for x in ("--experts4", "--r-shared", "--warmup", "--lr-floor")))

    if not a.keep: shutil.rmtree(root, ignore_errors=True)
    print(f"\n{'ALL PASS' if not FAILS else f'{len(FAILS)} FAILED: ' + ', '.join(FAILS)}")
    sys.exit(1 if FAILS else 0)


if __name__ == "__main__":
    main()
