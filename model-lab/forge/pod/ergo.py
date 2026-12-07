"""Ergo's layout, shared by the Forge's pod scripts (Lightsmith, 7 Dec 2026).

Amazon's Ergo 1.1T-A55B: 64 layers (the first dense, 63 mixture of experts), 256 experts a layer of which 8 are picked
per word plus 1 shared expert, a sigmoid router with a per-expert bias that only steers the pick, ReLU squared experts
with no gate part (up and down only), an RMS norm after each expert with its own scale, and sliding-window attention
(512 words, with RoPE) with every fourth layer global and position-free (NoPE). Facts from transformers' own Ergo class
(models/ergo/modeling_ergo.py, transformers 5.27) and llama.cpp's (src/models/ergo.cpp, arch "ergo").

On disk (what save_pretrained writes, and the release's own layout; transformers renames it as it loads):
  layers.N.feed_forward.up_proj                  [experts, width, neurons]   expert first
  layers.N.feed_forward.down_proj                [experts, neurons, width]   expert first
  layers.N.feed_forward.expert_output_norm.scale [experts, width]            expert first
  layers.N.feed_forward.router_bias              [experts]                   steers the pick only
  layers.N.feed_forward.gate_kernel              [width, experts]            the router, EXPERT LAST
  layers.N.feed_forward.shared_*                 the shared expert, never cut
Loaded (in transformers): model.layers.N.mlp.experts.{up_proj, down_proj, post_expert_norm.weight},
mlp.gate.linear.weight [experts, width], mlp.gate.e_score_correction_bias, mlp.shared_experts.

Router masking: the router picks the top 8 of (sigmoid score + bias) and weighs the picks by the score alone, so a bias
of MASK on an expert means it is never picked, and the words' weights are untouched. A "0-bit" cut drops the expert's
weights from the file and masks its slot where a layer keeps fewer experts than the file holds.
"""
import re
import torch
import torch.nn.functional as F

MASK = -1.0e4  # sigmoid scores are 0..1, so this bias keeps an expert out of every pick (and fits BF16 and F16)

# The release's own names (what prune.py and fold.py read and write); an MXFP4 release adds _blocks/_scales, expert first too.
EXPERT_FIRST = re.compile(r"^layers\.(\d+)\.feed_forward\.(up_proj|down_proj|expert_output_norm\.scale|router_bias)(_blocks|_scales)?$")
EXPERT_LAST = re.compile(r"^layers\.(\d+)\.feed_forward\.gate_kernel$")


def is_ergo(cfg):
    return str((cfg or {}).get("model_type", "")).lower() == "ergo"


def moe_layers(cfg):
    """The layer numbers that have experts ("sparse" in mlp_layer_types, else every layer after the dense ones)."""
    n = cfg["num_hidden_layers"]
    kinds = cfg.get("mlp_layer_types")
    if kinds: return [i for i, k in enumerate(kinds) if k == "sparse"]
    return list(range(cfg.get("num_dense_blocks", 1), n))


def is_experts(mod):
    """transformers' Ergo experts module: up and down as one tensor per layer, no gate part."""
    return hasattr(mod, "up_proj") and hasattr(mod, "down_proj") and hasattr(mod, "post_expert_norm") and not hasattr(mod, "gate_up_proj")


def expert_out(ex, e, x):
    """What expert e writes for the rows x [tokens, width]: relu(x @ up)^2 @ down, then its own RMS norm and scale."""
    h = ex.act_fn(x @ ex.up_proj[e].to(x.dtype)) @ ex.down_proj[e].to(x.dtype)
    n = F.rms_norm(h.float(), (h.shape[-1],), eps=ex.post_expert_norm.eps)
    return (n * ex.post_expert_norm.weight[e].float()).to(x.dtype)


def qwen_expert_out(ex, e, x):
    g, u = F.linear(x, ex.gate_up_proj[e]).chunk(2, dim=-1)
    return F.linear(ex.act_fn(g) * u, ex.down_proj[e])


def out_fn(ex):
    """The per-expert output for this experts module, or None when its layout is unknown here."""
    if is_experts(ex): return expert_out
    if hasattr(ex, "gate_up_proj") and hasattr(ex, "down_proj") and hasattr(ex, "act_fn") and ex.gate_up_proj.dim() == 3:
        # Qwen keeps [E, 2I, H]; GPT-OSS keeps [E, H, 2I] with biases and its own activation: not handled here
        if ex.gate_up_proj.shape[-1] == ex.down_proj.shape[1]: return qwen_expert_out
    return None


@torch.no_grad()
def similarity(ex, x, chunk=32):
    """Output similarity: every expert run on the same sample of words x [S, width]; the cosine of two experts' outputs,
    word by word, averaged over the words. [E, E], 1 on the diagonal. Experts that write alike are the ones to merge."""
    f = out_fn(ex)
    E = ex.up_proj.shape[0] if is_experts(ex) else ex.gate_up_proj.shape[0]
    x = x.to(ex.down_proj.device, ex.down_proj.dtype)
    outs = []
    for s in range(0, E, chunk):
        outs.append(torch.stack([F.normalize(f(ex, e, x).float(), dim=-1) for e in range(s, min(E, s + chunk))]))
    o = torch.cat(outs)  # [E, S, H], unit rows
    S = o.shape[1]
    sim = torch.einsum("ash,bsh->ab", o, o) / max(S, 1)
    return sim.clamp(-1, 1).cpu()


def neighbours(sim, top=8):
    """Per expert, its `top` most alike other experts as [id, similarity] pairs (for the counts file and the Lab)."""
    E = sim.shape[0]
    s = sim.clone(); s.fill_diagonal_(-2)
    v, i = s.topk(min(top, E - 1), dim=1)
    return [[[int(a), round(float(b), 4)] for a, b in zip(ii, vv)] for ii, vv in zip(i.tolist(), v.tolist())]


def mask_experts(model, masked):
    """Router masking on a loaded model: masked = {layer number: [expert ids]}. The bias is a buffer and is never trained,
    so a heal keeps the mask."""
    import family as FAM
    for li, layer in enumerate(FAM.layers(model)):
        ids = masked.get(li) or masked.get(str(li))
        if not ids: continue
        g = getattr(layer.mlp, "gate", None)
        b = getattr(g, "e_score_correction_bias", None)
        if b is None: raise SystemExit(f"router masking: layer {li} has no router bias to mask with (not an Ergo layer)")
        b[torch.tensor(ids, dtype=torch.long)] = MASK
