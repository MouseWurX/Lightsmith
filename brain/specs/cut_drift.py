#!/usr/bin/env python3
"""Quick drift of a file with experts cut, before Lamplight has the load-time keep list (ask A4). The "server path" of
SCORING.md: llama-perplexity can't cut experts, so the file runs in Lamplight's llama-server, the cut goes in through
0001's live expert mask, and the server scores the quick text's own tokens with 0015's prompt odds (top K a place).

  cut_drift.py --server http://127.0.0.1:8080 --ref quick.kld [--keep keep.json] [--k 128] [--out r.json]

The server must be started with --prompt-odds-max 2048 (or more) and -c at least the reference's n_ctx, one slot.
keep.json is 0001's shape: {"keep": [[experts kept in layer 0], null, ...]} (null = all). Without --keep, the mask is
cleared (all experts on), which is the paired "uncut" number for the same file.

What it measures: for each place the reference scores (the second half of each chunk, as llama-perplexity does), the
KL divergence from the reference's odds to the server's, with every word outside the server's top K lumped into one
"rest" bucket on both sides. Lumping never raises a KL divergence, so this is a lower bound of the true value; with
K = 128 the rest is small. It is not the same number as llama-perplexity's: compare a cut only with the same file
uncut, measured this way (the difference is the cut's cost). Same top word is exact.

Superseded once Lamplight 0308 (LAMPLIGHT_EXPERT_SKIP=keep.json, PR 84) has passed a card run and is in the Lab's
build: then cuts are scored exactly with llama-perplexity and the keep list at load (SCORING.md section 2), and this
program is only a cross-check.

DRAFT, 8 Dec 2026, checked against a stand-in server (test/run_cut_drift_test.py), never against a real Lamplight.
Field names follow Lamplight's ENGINE-MAP for 0001 and 0015. GPL-3.0-or-later."""
import argparse, json, math, struct, sys, urllib.parse, urllib.request

import numpy as np


def post(url, body):
    """no whole-request time limit (our rule for model servers); main() checks /health first"""
    req = urllib.request.Request(url, data=json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req) as r: return json.loads(r.read())


def healthy(base):
    try:
        with urllib.request.urlopen(base + "/health", timeout=10) as r: return r.status == 200
    except OSError: return False


def read_ref(path):
    """llama-perplexity's --kl-divergence-base file: "_logits_", u32 n_ctx, i32 n_vocab, i32 n_chunk,
    i32 tokens[n_ctx * n_chunk], then per chunk (n_ctx - 1 - n_ctx/2) rows of nv uint16, nv = 2*((n_vocab+1)/2) + 4;
    a row's first two floats are scale and min, then one uint16 a word: log p = scale * u + min"""
    with open(path, "rb") as f: head = f.read(20)
    if head[:8] != b"_logits_": raise SystemExit(f"{path} is not a llama-perplexity reference file")
    n_ctx, n_vocab, n_chunk = struct.unpack("<Iii", head[8:20])
    toks = np.fromfile(path, dtype="<i4", count=n_ctx * n_chunk, offset=20).reshape(n_chunk, n_ctx)
    nv = 2 * ((n_vocab + 1) // 2) + 4; first = n_ctx // 2; rows = n_ctx - 1 - first
    odds = np.memmap(path, dtype="<u2", mode="r", offset=20 + 4 * n_ctx * n_chunk, shape=(n_chunk, rows, nv))
    return n_ctx, n_vocab, n_chunk, first, toks, odds


def ref_logp(row, n_vocab):
    sc, mn = np.frombuffer(np.ascontiguousarray(row[:4]).tobytes(), "<f4")
    return sc * row[4:4 + n_vocab].astype(np.float64) + mn


def lumped_kld(lp_ref, top_ids, top_lp):
    """KL(ref || cand) over the candidate's top K words plus one bucket for every other word"""
    p = np.exp(lp_ref); p /= p.sum()
    ids = np.asarray(top_ids, dtype=np.int64); q = np.exp(np.asarray(top_lp, dtype=np.float64))
    ps = p[ids]; p_rest = max(1.0 - ps.sum(), 0.0); q_rest = max(1.0 - q.sum(), 1e-12)
    m = ps > 0
    k = float((ps[m] * (np.log(ps[m]) - np.log(q[m]))).sum())
    if p_rest > 0: k += p_rest * (math.log(p_rest) - math.log(q_rest))
    return max(k, 0.0)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--server", required=True); ap.add_argument("--ref", required=True)
    ap.add_argument("--keep", default=""); ap.add_argument("--k", type=int, default=128); ap.add_argument("--out", default="")
    a = ap.parse_args()
    n_ctx, n_vocab, n_chunk, first, toks, odds = read_ref(a.ref)
    print(f"step Score {'the cut' if a.keep else 'the file uncut'} through the live expert mask", flush=True)
    s = a.server.rstrip("/")
    if not healthy(s): raise SystemExit(f"{s}/health does not answer: is Lamplight's llama-server running?")
    keep = json.load(open(a.keep, encoding="utf-8"))["keep"] if a.keep else None
    post(s + "/expert-mask", {"keep": keep})
    bos = post(s + "/tokenize", {"content": "", "add_special": True}).get("tokens", [])
    klds, same = [], 0
    for c in range(n_chunk):
        prompt = [int(t) for t in toks[c]]
        if bos: prompt[0] = int(bos[0])                       # as llama-perplexity: BOS replaces the chunk's first token
        r = post(s + "/completion", {"prompt": prompt, "n_predict": 0, "cache_prompt": False,
                                     "prompt_odds": a.k, "prompt_odds_from": first + 1})
        po = r["prompt_odds"]
        if po["from"] != first + 1 or po["n"] < n_ctx - 1 - first:
            raise SystemExit(f"chunk {c}: the server scored from {po['from']}, {po['n']} places; wanted {first + 1}, {n_ctx - 1 - first}")
        for j in range(n_ctx - 1 - first):
            lp = ref_logp(odds[c, j], n_vocab)
            klds.append(lumped_kld(lp, po["top_ids"][j], po["top"][j]))
            same += int(int(np.argmax(lp)) == int(po["top_ids"][j][0]))
        print(f"progress {(c + 1) / n_chunk:.3f}", flush=True)
    post(s + "/expert-mask", {"keep": None})                  # leave the server as it was found
    k = np.array(klds); n = len(k)
    res = {"method": "cut-drift (server path, top-%d lumped)" % a.k, "places": n, "kld_mean": float(k.mean()),
           "kld_pm": float(k.std(ddof=1) / math.sqrt(n)) if n > 1 else 0.0, "same_top": same / n,
           "cut": bool(a.keep), "lower_bound": True}
    res["summary"] = [f"{'With the cut' if a.keep else 'Uncut'}: KLD {res['kld_mean']:.4f} +/- {res['kld_pm']:.4f}, same top word "
                      f"{100 * res['same_top']:.1f}%, over {n} places (top {a.k} words, the rest lumped: a lower bound).",
                      "Compare only with the same file measured this way with and without the cut; the difference is the cut's cost."]
    res["table"] = {"head": ["Measure", "Value"], "rows": [["Mean KLD (lower bound)", f"{res['kld_mean']:.5f}"],
                    ["+/-", f"{res['kld_pm']:.5f}"], ["Same top word", f"{100 * res['same_top']:.2f}%"], ["Places", str(n)],
                    ["Experts cut", "yes" if a.keep else "no"]]}
    print(json.dumps(res), flush=True)
    if a.out:
        with open(a.out, "w", encoding="utf-8") as f: json.dump(res, f, indent=1)


if __name__ == "__main__":
    main()
