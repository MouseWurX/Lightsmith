#!/usr/bin/env python3
"""Expert scoring for the cut, shared by count.py and countskills.py.

Two things are recorded per expert and layer while the model reads the pieces:
  counts  how many times the router picked the expert (what the Forge has always counted).
  mass    the sum, over those picks, of the router's weight for the expert times the size (L2 norm) of what the expert
          wrote. This is the REAP numerator (Router-weighted Expert Activation Pruning, arXiv 2510.13999).
REAP's own score is the average per pick, mass / counts: an expert that is picked rarely but pushes hard scores high,
one that is picked often and barely changes anything scores low. keep.py turns these into a keep list (--by).

Scoring runs each picked expert a second time to measure its output, so the counting pass costs about twice the expert
work. It is off unless asked for (score=True). If the model's expert module is not laid out the way this expects
(one [experts, out, in] tensor each for gate_up_proj and down_proj), scoring switches itself off with one line in the
log and the counts carry on, so a run never dies here. Ergo's experts (up and down only, ReLU squared, a norm after
each expert; see ergo.py) are measured too (Lightsmith, 7 Dec 2026).

Output similarity (similar=N, Lightsmith 7 Dec 2026): N words a layer are kept as they reach the experts (spread
evenly over the pieces read), and at the end every expert is run on the same N words, so two experts can be compared
by what they write (ergo.similarity). This is what expert merging (fold.py --by similar) groups by.
"""
import torch
import torch.nn.functional as F
import ergo as ERGO


class Scorer:
    def __init__(self, layers, E, device, score=False, similar=0):
        self.E = E
        self.score = bool(score)
        self.similar = int(similar or 0)
        self.layers = layers
        self.seen = [0] * len(layers)
        self.sample = [None] * len(layers)
        import family as FAM  # Qwen's router is mlp.gate, GPT-OSS's mlp.router; both give (logits, weights, indices)
        routers = [FAM.router(l.mlp) for l in layers]
        self.counts = [torch.zeros(E, dtype=torch.long, device=device) if g is not None else None for g in routers]
        self.mass = [torch.zeros(E, dtype=torch.float64, device=device) if c is not None else None for c in self.counts]
        self.hooks = []
        for i, l in enumerate(layers):
            if self.counts[i] is None: continue
            self.hooks.append(routers[i].register_forward_hook(self._count(i)))
            ex = getattr(l.mlp, "experts", None)
            if self.similar and ex is not None and ERGO.out_fn(ex) is not None:
                self.hooks.append(ex.register_forward_pre_hook(self._keep_words(i), with_kwargs=True))
            if not self.score: continue
            if ex is None or ERGO.out_fn(ex) is None:
                self._off("the expert weights are not one tensor per layer"); continue
            self.hooks.append(ex.register_forward_pre_hook(self._measure(i), with_kwargs=True))

    def _off(self, why):
        if self.score: print(f"REAP scoring is off for this run ({why}); counting picks only", flush=True)
        self.score = False

    def _count(self, i):
        def hook(mod, inp, out):
            c = self.counts[i]
            c += torch.bincount(out[2].reshape(-1), minlength=self.E).to(c.device)  # spread models: the router may sit on another card
        return hook

    def _keep_words(self, i):
        """Keep up to `similar` words a layer for the similarity pass: every word until full, then a fair random swap
        (reservoir sampling), so the sample is spread over all the pieces read, not just the first."""
        def hook(mod, args, kwargs):
            hs = args[0] if len(args) > 0 else kwargs.get("hidden_states")
            x = hs.reshape(-1, hs.shape[-1]).detach()
            n, m, seen = self.similar, x.shape[0], self.seen[i]
            if self.sample[i] is None: self.sample[i] = torch.zeros(n, x.shape[1])
            pos = torch.arange(seen, seen + m)                       # each word's place in everything read so far
            slot = torch.where(pos < n, pos, (torch.rand(m) * (pos + 1).float()).long())  # reservoir: word k stays with odds n/(k+1)
            take = (slot < n).nonzero(as_tuple=True)[0]
            if len(take): self.sample[i][slot[take]] = x[take.to(x.device)].to("cpu", torch.float32)
            self.seen[i] = seen + m
            return None
        return hook

    def similar_rows(self):
        """Per layer, the [E, E] output similarity (None for a layer without experts or words). Runs every expert on the
        kept words, so call it once, after the reading."""
        out = []
        for i, l in enumerate(self.layers):
            if self.sample[i] is None: out.append(None); continue
            x = self.sample[i][: min(self.seen[i], self.similar)]
            out.append(ERGO.similarity(l.mlp.experts, x))
        return out

    def _measure(self, i):
        def hook(mod, args, kwargs):
            if not self.score: return None
            try:
                hs = args[0] if len(args) > 0 else kwargs.get("hidden_states")
                idx = args[1] if len(args) > 1 else kwargs.get("top_k_index")
                w = args[2] if len(args) > 2 else kwargs.get("top_k_weights")
                add_mass(self.mass[i], mod, hs, idx, w)
            except Exception as e:  # never let the measuring stop a count
                self._off(str(e)[:120])
            return None
        return hook

    def zero(self):
        for c, m in zip(self.counts, self.mass):
            if c is not None: c.zero_(); m.zero_()

    def count_rows(self):
        return [c.tolist() if c is not None else None for c in self.counts]

    def mass_rows(self):
        """None when scoring was off (or switched itself off part way, when the numbers would be partial)."""
        if not self.score: return None
        return [[round(v, 6) for v in m.tolist()] if m is not None else None for m in self.mass]


def add_mass(mass, ex, hidden_states, top_k_index, top_k_weights):
    """mass[e] += sum over the words that picked expert e of (router weight * |expert e's output|)."""
    f = ERGO.out_fn(ex)
    H = hidden_states.shape[-1]
    hs = hidden_states.reshape(-1, H); T = hs.shape[0]
    idx = top_k_index.reshape(T, -1); k = idx.shape[1]
    flat_e = idx.reshape(-1); flat_w = top_k_weights.reshape(-1).double()
    flat_t = torch.arange(T, device=hs.device).repeat_interleave(k)
    for e in torch.unique(flat_e).tolist():
        sel = (flat_e == e).nonzero(as_tuple=True)[0]
        x = hs[flat_t[sel]]
        y = f(ex, e, x)
        mass[e] += (y.float().norm(dim=-1).double() * flat_w[sel].to(y.device)).sum().to(mass.device)
