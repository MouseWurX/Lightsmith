#!/usr/bin/env python3
"""Count which experts a (healed) Bob picks on the lessons, so the next rung can be cut from it.
Writes expert-counts JSON in the same shape as the lab's count-experts.mjs: {"experts": E, "layers": [[count]...], "keep": {...}}.
  count.py --model <dir> --lessons <dir> --out counts.json [--lessons-max 600] [--jobs coding,...]
Lightsmith, 7 Dec 2026 (Ergo): --similar N also keeps N words a layer and measures how alike the experts' outputs are
(reap.py, ergo.py): "similar" in the JSON lists each expert's 8 most alike, and <out>.similar.pt holds the full [E, E]
tables for fold.py --by similar. --spread lays the model over every card on the machine (and --cpu-gb more in the
processor's memory), for models too big for one card.
"""
import argparse, json, os, random
import torch
from transformers import AutoTokenizer
import data as D, family as FAM
from reap import Scorer

def chunked(rows, n, w, share):
    """n chunks of w words: round(n * share) from the neutral text (ids starting "g:"), the rest from the lessons, each
    side packed end to end in its (seeded) order. Fewer when a side runs out, and says so."""
    def pack(side, want):
        out, buf = [], []
        for r in side:
            buf.extend(r["ids"])
            while len(buf) >= w and len(out) < want: out.append({"id": f"chunk:{len(out)}", "ids": buf[:w]}); buf = buf[w:]
            if len(out) >= want: break
        return out
    want_g = round(n * share); want_l = n - want_g
    les = pack([r for r in rows if not str(r["id"]).startswith("g:")], want_l)
    gen = pack([r for r in rows if str(r["id"]).startswith("g:")], want_g)
    print(f"counting text: {len(les)} chunks of lessons and {len(gen)} of neutral text, {w} words each"
          + ("" if (len(les), len(gen)) == (want_l, want_g) else f" (asked for {want_l} and {want_g}: not enough text)"), flush=True)
    return les + gen


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", required=True); ap.add_argument("--lessons", required=True); ap.add_argument("--out", required=True)
    ap.add_argument("--lessons-max", type=int, default=600); ap.add_argument("--max-len", type=int, default=8192)
    ap.add_argument("--jobs", default=None); ap.add_argument("--general-only", action="store_true"); ap.add_argument("--think", action="store_true"); ap.add_argument("--cache", default="lessons-tok.pt"); ap.add_argument("--general", default=None); ap.add_argument("--general-tokens", type=int, default=0); ap.add_argument("--device", default="cuda")
    ap.add_argument("--reap", action="store_true", help="also record the REAP scores (about twice the expert work)")
    ap.add_argument("--similar", type=int, default=0, help="words a layer kept for the output similarity of the experts (0: off; 256 is plenty)")
    ap.add_argument("--spread", action="store_true", help="lay the model over every card on this machine")
    ap.add_argument("--cpu-gb", type=int, default=0, help="with --spread: processor memory for what doesn't fit on the cards (slow)")
    # Lightsmith, 8 Dec 2026 (Models' Ergo numbers): count on N chunks of W words, a share of them neutral text (--general),
    # the rest the training lessons, packed end to end; the same seed every run. Instead of --lessons-max pieces.
    ap.add_argument("--chunks", type=int, default=0, help="count on this many chunks of --chunk-words words (Models: 1024)")
    ap.add_argument("--chunk-words", type=int, default=2048)
    ap.add_argument("--general-share", type=float, default=0.4, help="with --chunks: share of the chunks from the neutral text (Models: 0.4)")
    a = ap.parse_args()
    tok = AutoTokenizer.from_pretrained(a.model)
    data = D.build_all(tok, a.lessons, a.max_len, a.cache, a.general, a.general_tokens)
    rows = data["train"]
    if a.general_only:
        rows = [r for r in rows if str(r["id"]).startswith("g:")]
    elif a.jobs:
        want = set(a.jobs.split(","))
        jobs = {l["idea"]: l.get("job") for l in D.load_lessons(a.lessons)[0]}
        rows = [r for r in rows if jobs.get(r["id"]) in want]
    if a.think:
        rows = [r for r in rows if r.get("think")]
    print(f"counting on {len(rows)} pieces" + (f" (jobs {a.jobs})" if a.jobs else "") + (" general text" if a.general_only else "") + (" thinking only" if a.think else ""), flush=True)
    random.seed(1); random.shuffle(rows)
    if a.chunks: rows = chunked(rows, a.chunks, a.chunk_words, a.general_share)
    else: rows = rows[: a.lessons_max]
    model, first = FAM.load_for(a.model, a.device, a.spread, a.cpu_gb)
    model.eval(); spread = first != a.device
    print(f"brain family: {FAM.family(a.model)}", flush=True)
    layers = FAM.layers(model)
    E = FAM.num_experts(model.config)
    scorer = Scorer(layers, E, "cpu" if spread else a.device, score=a.reap, similar=a.similar)
    with torch.no_grad():
        for n, r in enumerate(rows):
            model(input_ids=torch.tensor(r["ids"], device=first)[None], logits_to_keep=1, use_cache=False)
            if n % 100 == 0: print(f"{n}/{len(rows)}", flush=True)
    rows_out = scorer.count_rows(); mass = scorer.mass_rows()
    keep = {}
    for k in (176, 128, 80, 64, 48, 32, 24, 16, 8):
        if k < E: keep[str(k)] = [sorted(sorted(range(E), key=lambda e: (-row[e], e))[:k]) if row else None for row in rows_out]
    out = {"file": a.model, "experts": E, "lessons": len(rows), "layers": rows_out, "keep": keep}
    if mass: out["mass"] = mass  # REAP: router weight x output size, summed over the picks (see reap.py)
    if a.similar:
        import ergo as ERGO
        print(f"output similarity: every expert on {a.similar} words a layer", flush=True)
        with torch.no_grad(): sims = scorer.similar_rows()
        if any(x is not None for x in sims):
            out["similar"] = [ERGO.neighbours(x) if x is not None else None for x in sims]
            out["similar_words"] = a.similar
            torch.save({"experts": E, "layers": [x.half() if x is not None else None for x in sims]}, a.out + ".similar.pt")
            print(f"wrote {a.out}.similar.pt", flush=True)
        else: print("output similarity: this model's experts are not laid out as one tensor per layer; skipped", flush=True)
    json.dump(out, open(a.out, "w"))
    cover = lambda row, k: sum(sorted(row, reverse=True)[:k]) / max(sum(row), 1)
    have = [r for r in rows_out if r]
    print("coverage (avg over layers): " + ", ".join(f"{k}: {100 * sum(cover(r, k) for r in have) / len(have):.1f}%" for k in (176, 128, 80, 48, 32, 16, 8) if k < E))
    print(f"wrote {a.out}")

if __name__ == "__main__":
    main()
