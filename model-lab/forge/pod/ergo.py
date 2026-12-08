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
def similarity(ex, x, chunk=128):
    """Output similarity: every expert run on the same sample of words x [S, width]; the cosine of two experts' outputs,
    word by word, averaged over the words. [E, E], 1 on the diagonal. Experts that write alike are the ones to merge.
    Worked a slice of words at a time and summed, so only [E, chunk, width] is ever held, never every output at once
    (Models' numbers, 8 Dec 2026: 2,048 words a layer; all of them at once would be 8.6 GB a layer in BF16)."""
    f = out_fn(ex)
    E = ex.up_proj.shape[0] if is_experts(ex) else ex.gate_up_proj.shape[0]
    dev = ex.down_proj.device
    x = x.to(dev, ex.down_proj.dtype)
    S = x.shape[0]
    sim = torch.zeros(E, E, dtype=torch.float64, device=dev)
    for s in range(0, S, chunk):
        xs = x[s:s + chunk]
        o = torch.stack([F.normalize(f(ex, e, xs).float(), dim=-1) for e in range(E)])  # [E, chunk, H], unit rows
        sim += torch.einsum("ash,bsh->ab", o, o).double()
        del o
    return (sim / max(S, 1)).clamp(-1, 1).float().cpu()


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


# ---------------------------------------------------------------- experts frozen in 4 bits (QLoRA-style)
# Models' numbers (8 Dec 2026): when a cut keeps more experts than a BF16 heal fits on one 8 x H200 machine, the LoRA heal
# runs with the routed experts frozen in 4 bits (Dettmers et al. 2023, QLoRA), about a quarter of their BF16 memory.
# Lightsmith's own simple format, needing only torch: signed 4-bit codes, two to a byte, one BF16 scale per 64 weights
# along each expert's input side (absmax / 7). Only the slots a layer really keeps are stored: masked spare slots
# (prune.py --mask) are never picked, so they cost nothing here. The LoRA trains in full precision beside them.

Q4_GROUP = 64


def q4_pack(w):
    """w [in, out] (one expert's up or down, stored [in, out]) -> (codes uint8 [in/2, out], scales bf16 [in/64, out])."""
    i, o = w.shape
    G = next((x for x in (Q4_GROUP, 32, 16, 8) if i % x == 0), None)  # 64 on the real model; small stand-ins use less
    assert G, f"4-bit experts need an input side that is a multiple of 8, got {i}"
    g = w.float().reshape(i // G, G, o)
    sc = (g.abs().amax(dim=1, keepdim=True) / 7.0).clamp_min(1e-12)
    q = torch.clamp(torch.round(g / sc), -7, 7).to(torch.int8).reshape(i, o) + 8  # 1..15
    codes = (q[0::2] | (q[1::2] << 4)).to(torch.uint8)
    return codes, sc.reshape(i // G, o).to(torch.bfloat16)


def q4_unpack(codes, sc, dtype=torch.bfloat16):
    lo = (codes & 0x0F).to(torch.int8) - 8; hi = (codes >> 4).to(torch.int8) - 8
    i2, o = codes.shape
    q = torch.stack([lo, hi], dim=1).reshape(i2 * 2, o).float()
    G = i2 * 2 // sc.shape[0]
    return (q.reshape(-1, G, o) * sc.float().unsqueeze(1)).reshape(i2 * 2, o).to(dtype)


class Q4Experts(torch.nn.Module):
    """One layer's routed experts frozen in 4 bits. slots: the slot numbers stored (the rest are masked, never picked)."""
    def __init__(self, up, down, slots, device):
        super().__init__()
        self.slots = list(slots)
        self.row = {e: n for n, e in enumerate(self.slots)}
        packs = [(q4_pack(up[e].to(device)), q4_pack(down[e].to(device))) for e in self.slots]
        self.register_buffer("up_codes", torch.stack([p[0][0] for p in packs]) if packs else torch.empty(0, dtype=torch.uint8, device=device))
        self.register_buffer("up_scales", torch.stack([p[0][1] for p in packs]) if packs else torch.empty(0, device=device))
        self.register_buffer("down_codes", torch.stack([p[1][0] for p in packs]) if packs else torch.empty(0, dtype=torch.uint8, device=device))
        self.register_buffer("down_scales", torch.stack([p[1][1] for p in packs]) if packs else torch.empty(0, device=device))

    def up(self, e, dtype):
        n = self.row[e]; return q4_unpack(self.up_codes[n], self.up_scales[n], dtype)

    def down(self, e, dtype):
        n = self.row[e]; return q4_unpack(self.down_codes[n], self.down_scales[n], dtype)


def q4_install(ex):
    """Gives a layer's experts held in 4 bits (ex.q4) a forward that unpacks each used expert in turn (the stock one
    needs the BF16 weights). lora.attach puts its own over it; lora.merge_all puts this one back."""
    import types
    import torch.nn.functional as F
    def forward(self, hidden_states, top_k_index, top_k_weights):
        T, H = hidden_states.shape; k = top_k_index.shape[1]
        out = torch.zeros_like(hidden_states)
        flat_e = top_k_index.reshape(-1); flat_t = torch.arange(T, device=hidden_states.device).repeat_interleave(k); flat_w = top_k_weights.reshape(-1)
        for e in torch.unique(flat_e).tolist():
            sel = (flat_e == e).nonzero(as_tuple=True)[0]
            x = hidden_states[flat_t[sel]]
            y = self.act_fn(x @ self.q4.up(e, x.dtype)) @ self.q4.down(e, x.dtype)
            n = F.rms_norm(y.float(), (y.shape[-1],), eps=self.post_expert_norm.eps)
            y = (n * self.post_expert_norm.weight[e].float()).to(y.dtype) * flat_w[sel, None].to(y.dtype)
            out.index_add_(0, flat_t[sel], y.to(out.dtype))
        return out
    ex.forward = types.MethodType(forward, ex)


def masked_slots(gate):
    """Slot numbers the router never picks (bias at the mask)."""
    b = gate.e_score_correction_bias
    return set((b <= MASK / 2).nonzero(as_tuple=True)[0].tolist())


@torch.no_grad()
def freeze_experts_4bit(model, devices=None):
    """Swap every Ergo layer's routed experts for Q4Experts on the card the layer runs on. Returns GB stored."""
    import family as FAM
    total = 0
    for layer in FAM.layers(model):
        ex = getattr(layer.mlp, "experts", None)
        if ex is None or not is_experts(ex): continue
        dev = layer.mlp.gate.linear.weight.device
        if dev.type != "cuda" and torch.cuda.is_available() and devices: dev = torch.device(devices(layer))
        keep = [e for e in range(ex.up_proj.shape[0]) if e not in masked_slots(layer.mlp.gate)]
        ex.q4 = Q4Experts(ex.up_proj.data, ex.down_proj.data, keep, dev)
        total += sum(b.numel() * b.element_size() for b in ex.q4.buffers())
        # the BF16 experts leave memory: what stays is a 0-size stand-in with the right shape facts for is_experts
        E, H, I = ex.up_proj.shape
        ex.q4.shape = (E, H, I)
        ex.up_proj = torch.nn.Parameter(torch.empty(0, device=dev), requires_grad=False)
        ex.down_proj = torch.nn.Parameter(torch.empty(0, device=dev), requires_grad=False)
        q4_install(ex)
    return total / 1e9


# The release's names <-> transformers' names, for writing a healed model back in the release's own layout
# (transformers 5.27 conversion_mapping.py "ergo", reversed). (disk pattern, model pattern, transposed)
_RENAMES = [
    (r"^tok_embeddings\.", "model.embed_tokens."), (r"^norm\.", "model.norm."), (r"^output\.", "lm_head."), (r"^layers\.", "model.layers."),
    (r"\.attention_norm\.", ".input_layernorm."), (r"\.post_attention_norm\.", ".post_attention_layernorm."),
    (r"\.ffn_norm\.", ".pre_feedforward_layernorm."), (r"\.post_ffn_norm\.", ".post_feedforward_layernorm."),
    (r"\.post_attention_residual\.scale$", ".attention_residual_gate.weight"), (r"\.post_ffn_residual\.scale$", ".feedforward_residual_gate.weight"),
    (r"\.attention\.wqkv\.", ".self_attn.qkv_proj."), (r"\.attention\.wo\.", ".self_attn.o_proj."),
    (r"\.attention\.q_norm\.", ".self_attn.q_norm."), (r"\.attention\.k_norm\.", ".self_attn.k_norm."),
    (r"\.feed_forward\.up\.", ".mlp.up_proj."), (r"\.feed_forward\.down\.", ".mlp.down_proj."),
    (r"\.feed_forward\.router_bias$", ".mlp.gate.e_score_correction_bias"),
    (r"\.feed_forward\.expert_output_norm\.scale$", ".mlp.experts.post_expert_norm.weight"),
    (r"\.feed_forward\.shared_expert_output_norm\.scale$", ".mlp.shared_experts.norm.weight"),
]
_TRANSPOSED = [(r"\.feed_forward\.gate_kernel$", ".mlp.gate.linear.weight"), (r"\.feed_forward\.shared_up_proj$", ".mlp.shared_experts.up_proj.weight"),
               (r"\.feed_forward\.shared_down_proj$", ".mlp.shared_experts.down_proj.weight")]


def disk_to_model(name):
    """A tensor name in the release -> (transformers' parameter name, transposed?), or None for routed expert weights."""
    if re.search(r"\.feed_forward\.(up_proj|down_proj)$", name): return None
    n = name; t = False
    for a, b in _TRANSPOSED:
        if re.search(a, n): n = re.sub(a, b, n); t = True
    for a, b in _RENAMES:
        n = re.sub(a, b, n)
    return n, t


def _shards(path):
    import json, os
    idx = os.path.join(path, "model.safetensors.index.json")
    if os.path.exists(idx): return sorted(set(json.load(open(idx))["weight_map"].values()))
    return ["model.safetensors"]


def _set(model, name, value):
    mod = model
    *parts, last = name.split(".")
    for p in parts: mod = getattr(mod, p)
    if last in mod._parameters:
        old = mod._parameters[last]
        mod._parameters[last] = torch.nn.Parameter(value.to(old.dtype), requires_grad=False)
    elif last in mod._buffers:
        mod._buffers[last] = value.to(mod._buffers[last].dtype)
    else:
        raise KeyError(f"{name}: not in the model")


@torch.no_grad()
def load_4bit(path, devices=None, dtype=torch.bfloat16):
    """An Ergo cut loaded with its routed experts frozen in 4 bits, never whole in BF16: the model is built empty, then
    each tensor is read from the files and put on its layer's card; the experts are packed to 4 bits as they are read
    (one layer's up or down at a time in the processor's memory). devices: card names to spread the layers over
    (None: the processor, for tests). Masked spare slots are not stored. dtype: the rest of the model (float32 in tests)."""
    import json, os
    from accelerate import init_empty_weights
    from safetensors import safe_open
    from transformers import AutoConfig, AutoModelForCausalLM
    import family as FAM
    cfg = AutoConfig.from_pretrained(path)
    with init_empty_weights(include_buffers=False):
        model = AutoModelForCausalLM.from_config(cfg, dtype=dtype)
    for layer in FAM.layers(model):  # the router stays float32, as it ships (Models: router float32, bias frozen)
        g = getattr(layer.mlp, "gate", None)
        if g is not None and hasattr(g, "e_score_correction_bias"): g.linear.to(torch.float32)
    n = cfg.num_hidden_layers
    devs = devices or ["cpu"]
    # layers spread evenly over the cards by number; the word table on the first card, the output on the last
    where = {li: devs[min(len(devs) - 1, li * len(devs) // n)] for li in range(n)}
    first, last = devs[0], devs[-1]
    def dev_of(mname):
        m = re.match(r"^model\.layers\.(\d+)\.", mname)
        if m: return where[int(m.group(1))]
        return last if mname.startswith(("lm_head", "model.norm")) else first
    pending, done, layers = {}, set(), FAM.layers(model)
    for shard in _shards(path):
        with safe_open(os.path.join(path, shard), "pt") as f:
            for name in f.keys():
                m = re.match(r"^layers\.(\d+)\.feed_forward\.(up_proj|down_proj)$", name)
                if m:
                    pending.setdefault(int(m.group(1)), {})[m.group(2)] = f.get_tensor(name)
                    continue
                mn, t = disk_to_model(name)
                v = f.get_tensor(name)
                _set(model, mn, (v.t() if t else v).contiguous().to(dev_of(mn)))
                done.add(mn)
    # experts last, once every router bias is in (the mask decides which slots are stored)
    for li, parts in sorted(pending.items()):
        layer = layers[li]; ex = layer.mlp.experts
        dev = where[li]
        layer.mlp.gate.e_score_correction_bias.data = layer.mlp.gate.e_score_correction_bias.data.to(dev)
        keep = [e for e in range(parts["up_proj"].shape[0]) if e not in masked_slots(layer.mlp.gate)]
        ex.q4 = Q4Experts(parts["up_proj"], parts["down_proj"], keep, dev)
        ex.q4.shape = tuple(parts["up_proj"].shape)
        ex.up_proj = torch.nn.Parameter(torch.empty(0, device=dev), requires_grad=False)
        ex.down_proj = torch.nn.Parameter(torch.empty(0, device=dev), requires_grad=False)
        q4_install(ex)
        del parts
    missing = [k for k, p in model.named_parameters() if p.device.type == "meta"]
    if missing: raise SystemExit(f"4-bit load: {len(missing)} weights were not in the files, e.g. {missing[0]}")
    for mname, b in list(model.named_buffers()):  # rotary tables and router biases: onto their layer's card
        _set(model, mname, b.to(dev_of(mname)))
    if devices and len(set(devices)) > 1:
        from accelerate import dispatch_model
        dm = {"model.embed_tokens": first, "model.rotary_emb": first, "model.norm": last, "lm_head": last}
        dm.update({f"model.layers.{li}": d for li, d in where.items()})
        model = dispatch_model(model, device_map=dm)
    return model.eval()


def lora_delta(lora, which, e):
    """The LoRA's change to expert slot e's up or down weight ([in, out], float32)."""
    A, B = (lora.A_u, lora.B_u) if which == "up_proj" else (lora.A_d, lora.B_d)
    return lora.scale * (A[e].float() @ B[e].float())


@torch.no_grad()
def save_healed(model, src, dst):
    """Writes a healed 4-bit-expert Ergo in the release's own layout, streaming from the uncut source files `src` (the
    cut the heal started from): each routed expert is its ORIGINAL BF16 weight plus its LoRA change (never the 4-bit
    copy), and every other tensor is the model's own, its LoRA folded in. Nothing is held whole in memory."""
    import json, os, shutil
    from safetensors import safe_open
    from safetensors.torch import save_file
    import family as FAM
    os.makedirs(dst, exist_ok=True)
    state = {k: v for k, v in model.state_dict().items()}
    layers = FAM.layers(model)
    weight_map = {}
    for shard in _shards(src):
        out = {}
        with safe_open(os.path.join(src, shard), "pt") as f:
            for name in f.keys():
                v = f.get_tensor(name)
                m = re.match(r"^layers\.(\d+)\.feed_forward\.(up_proj|down_proj)$", name)
                if m:
                    lora = getattr(layers[int(m.group(1))].mlp.experts, "lora", None)
                    if lora is not None and lora.mode == "lora":
                        v = v.float()
                        for e in range(v.shape[0]): v[e] += lora_delta(lora, m.group(2), e).to(v.device)
                        v = v.to(torch.bfloat16)
                    out[name] = v.contiguous(); continue
                mn, t = disk_to_model(name)
                w = state[mn].detach().to("cpu")
                out[name] = (w.t() if t else w).to(v.dtype).contiguous()
        save_file(out, os.path.join(dst, shard) + ".part", metadata={"format": "pt"}); os.replace(os.path.join(dst, shard) + ".part", os.path.join(dst, shard))
        for k in out: weight_map[k] = shard
    if len(_shards(src)) > 1 or os.path.exists(os.path.join(src, "model.safetensors.index.json")):
        json.dump({"metadata": {}, "weight_map": weight_map}, open(os.path.join(dst, "model.safetensors.index.json"), "w"), indent=1)
    for fn in os.listdir(src):
        if fn.endswith(".safetensors") or fn == "model.safetensors.index.json": continue
        p = os.path.join(src, fn)
        if os.path.isfile(p): shutil.copy(p, os.path.join(dst, fn))
