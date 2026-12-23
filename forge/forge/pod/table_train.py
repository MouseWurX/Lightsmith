#!/usr/bin/env python3
"""Train one tensor, Qwen 4's word-pair table, with every other weight frozen (Models spec word-table-train.md).

    python3 table_train.py --full <BF16 safetensors folder> --gguf <stock GGUF> --lessons <lessons.jsonl>
        --work <folder> --out <trained GGUF> --report <report.json>
        [--anchor-share 0.15] [--lr 1e-3] [--pull 1e-4] [--max-len 16384] [--warmup 50]
        [--anchor <text file>] [--anchor-lessons <lessons.jsonl>] [--fit-check] [--table-on-disk] [--ggml-lib <lib>]

How it trains (the recipe's numbers are Models'; they come in as arguments):
- The model loads from its BF16 safetensors. Every weight but the table is frozen and kept on the card in FP8 (e4m3,
  one scale per row); a module's weights are unpacked to BF16 only while it runs. Layers are recomputed in the
  backward pass, so a 16K sample fits one 80 GB card.
- The table (per_layer_token_embd, 160M rows x 128) stays in CPU RAM in BF16, or memory-mapped from the work folder
  with --table-on-disk (a machine with less RAM than the table). Each step copies only the rows the sample reads to
  the card, and a sparse Adam (no weight decay) updates only those rows, plus a pull of each row toward its stock value.
- Loss: next-word cross-entropy on the assistant's tokens (thinking, calls, answers; not tool results). A share of the
  steps (--anchor-share) is plain text held to the stock model's next-word odds (KL on the stock top 64, worked out
  once before training starts).
- Every 10% of the epoch the validation lessons (val.jsonl beside the lessons) are scored; two checks without a lower
  loss stop the run. The table at the best check is the one kept.
- Writes <work>/table.safetensors (only the trained tensor), then the trained GGUF through gguf_swap.py (every other
  tensor byte for byte the stock file's), and the report: rows touched, tokens, train and validation loss, anchor KL,
  rows changed by more than 1%.

--fit-check loads the model, runs one longest-sample step, prints the card's peak memory and stops (the spec's first
step on a rental). Lines `progress <0..1>` and `step <words>` are for the Lab (docs/lab-recipes.md).
Untested on a real card: unproven in our lab, as we have yet to test.
"""
import argparse
import json
import math
import os
import random
import re
import struct
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

TABLE_GGUF = "per_layer_token_embd.weight"
TABLE_HF = r"(per_layer|embed_tokens_per_layer|ple)"
WIKI_ZIP = "https://huggingface.co/datasets/ggml-org/ci/resolve/main/wikitext-2-raw-v1.zip"
TOPK = 64


def say(kind, text):
    print(f"{kind} {text}", flush=True)


# ---------------------------------------------------------------- the frozen backbone in FP8


def fp8_freeze(model, skip, device, min_size=1 << 16):
    """Every float weight of 2+ dims but `skip` goes to the card as FP8 with one scale per row, and is unpacked to
    BF16 by a hook while its module runs. Small weights (norms, biases) stay BF16 on the card. Answers bytes kept."""
    import torch

    kept = 0
    for mod in model.modules():
        packed = []
        for name, p in list(mod.named_parameters(recurse=False)):
            p.requires_grad_(False)
            if p is skip:
                continue
            if p.dim() >= 2 and p.numel() >= min_size and p.is_floating_point():
                w = p.data.to(device=device, dtype=torch.float32)
                flat = w.reshape(-1, w.shape[-1])
                scale = (flat.abs().amax(dim=1, keepdim=True) / 448.0).clamp(min=1e-12)
                q = (flat / scale).to(torch.float8_e4m3fn)
                del mod._parameters[name]
                mod.register_buffer(f"{name}_fp8", q, persistent=False)
                mod.register_buffer(f"{name}_scale", scale.to(torch.bfloat16), persistent=False)
                setattr(mod, name, None)
                packed.append((name, tuple(w.shape)))
                kept += q.numel() + scale.numel() * 2
                del w, flat
            else:
                p.data = p.data.to(device=device, dtype=torch.bfloat16)
                kept += p.numel() * 2
        if packed:
            def unpack(m, _args, packed=packed):
                for n, shape in packed:
                    q, s = getattr(m, f"{n}_fp8"), getattr(m, f"{n}_scale")
                    setattr(m, n, (q.to(torch.bfloat16) * s).reshape(shape))

            def drop(m, _args, _out, packed=packed):
                for n, _ in packed:
                    setattr(m, n, None)

            mod.register_forward_pre_hook(unpack)
            mod.register_forward_hook(drop)
        for name, b in list(mod.named_buffers(recurse=False)):
            if not name.endswith(("_fp8", "_scale")) and b is not None:
                mod._buffers[name] = b.to(device)
    return kept


# ---------------------------------------------------------------- the table, sparse


class SparseTable:
    """The trained tensor on the CPU (or memory-mapped), with Adam state only for rows that were read."""

    def __init__(self, weight, lr, pull, betas=(0.9, 0.999), eps=1e-8):
        import torch

        self.w = weight  # [rows, cols] bfloat16, CPU
        self.rows, self.cols = weight.shape
        self.slot = torch.full((self.rows,), -1, dtype=torch.int64)
        self.n = 0
        cap = 1 << 16
        self.m = torch.zeros(cap, self.cols)
        self.v = torch.zeros(cap, self.cols)
        self.stock = torch.zeros(cap, self.cols, dtype=torch.bfloat16)
        self.t = torch.zeros(cap, dtype=torch.int32)
        self.lr, self.pull, self.b1, self.b2, self.eps = lr, pull, betas[0], betas[1], eps
        self.best = None

    def _grow(self, need):
        import torch

        cap = self.m.shape[0]
        if need <= cap:
            return
        while cap < need:
            cap *= 2
        for k in ("m", "v", "stock"):
            old = getattr(self, k)
            new = torch.zeros(cap, self.cols, dtype=old.dtype)
            new[: self.n] = old[: self.n]
            setattr(self, k, new)
        t = torch.zeros(cap, dtype=torch.int32)
        t[: self.n] = self.t[: self.n]
        self.t = t

    def slots(self, rows):
        """Slots for these rows, making new ones (with the row's stock value kept) for rows not seen before."""
        import torch

        s = self.slot[rows]
        new = rows[s < 0]
        if new.numel():
            self._grow(self.n + new.numel())
            ids = torch.arange(self.n, self.n + new.numel())
            self.slot[new] = ids
            self.stock[ids] = self.w[new]
            self.n += new.numel()
            s = self.slot[rows]
        return s

    def step(self, rows, grad, lr_scale=1.0):
        """Adam on these rows only. rows: int64 CPU, unique; grad: float32 CPU [len(rows), cols]."""
        import torch

        s = self.slots(rows)
        w = self.w[rows].float()
        g = grad + 2.0 * self.pull * (w - self.stock[s].float())
        t = self.t[s] + 1
        self.t[s] = t
        m = self.m[s].mul_(self.b1).add_(g, alpha=1 - self.b1)
        v = self.v[s].mul_(self.b2).addcmul_(g, g, value=1 - self.b2)
        self.m[s], self.v[s] = m, v
        tf = t.float().unsqueeze(1)
        mh = m / (1 - self.b1 ** tf)
        vh = v / (1 - self.b2 ** tf)
        self.w[rows] = (w - self.lr * lr_scale * mh / (vh.sqrt() + self.eps)).to(self.w.dtype)

    def touched(self):
        import torch

        return torch.nonzero(self.slot >= 0).squeeze(1)

    def keep_best(self):
        r = self.touched()
        self.best = (r, self.w[r].clone())

    def restore_best(self):
        if self.best is not None:
            r, vals = self.best
            self.w[r] = vals

    def changed(self, share=0.01):
        """Rows whose value moved by more than `share` of their stock size (L2)."""
        r = self.touched()
        if not r.numel():
            return 0
        s = self.slot[r]
        stock = self.stock[s].float()
        d = (self.w[r].float() - stock).norm(dim=1)
        return int((d > share * stock.norm(dim=1).clamp(min=1e-12)).sum())


class TableLookup:
    """Stands in for the table's nn.Embedding: reads only the rows a call needs, on the card, as a leaf with a
    gradient. A call with the same rows in the same step (a recomputed layer) reuses its leaf."""

    def __init__(self, table, device, dtype):
        self.table, self.device, self.dtype = table, device, dtype
        self.leaves = []

    def __call__(self, idx):
        import torch

        uniq, inv = torch.unique(idx.reshape(-1), return_inverse=True)
        leaf = None
        for u, l in self.leaves:
            if u.numel() == uniq.numel() and torch.equal(u, uniq):
                leaf = l
                break
        if leaf is None:
            vals = self.table.w[uniq.cpu()]
            leaf = vals.to(self.device, torch.float32).requires_grad_(torch.is_grad_enabled())
            self.leaves.append((uniq, leaf))
        return leaf[inv].reshape(*idx.shape, self.table.cols).to(self.dtype)

    def grads(self):
        """(rows on the CPU, summed gradients on the CPU) over every leaf of this step; clears the leaves."""
        import torch

        us = [u for u, l in self.leaves if l.grad is not None]
        gs = [l.grad for u, l in self.leaves if l.grad is not None]
        self.leaves = []
        if not us:
            return None, None
        u = torch.cat(us)
        g = torch.cat(gs)
        rows, inv = torch.unique(u, return_inverse=True)
        out = torch.zeros(rows.numel(), g.shape[1], device=g.device).index_add_(0, inv, g)
        return rows.cpu(), out.cpu()


def swap_in_table(model, pattern, lookup_for):
    """Find the table (a 2-D nn.Embedding whose name matches `pattern`, 128 wide or as told) and put a TableLookup
    in its place. Answers (name, weight, the stand-in)."""
    import torch

    best = None
    for name, mod in model.named_modules():
        if isinstance(mod, torch.nn.Embedding) and re.search(pattern, name):
            if best is None or mod.weight.shape[0] > best[1].weight.shape[0]:
                best = (name, mod)
    if best is None:
        found = [n for n, p in model.named_parameters() if re.search(pattern, n)]
        raise SystemExit("The word table isn't an embedding module this program can stand in for" + (f" (found {', '.join(found[:3])})." if found else ". No tensor matches its name."))
    name, mod = best
    weight = mod.weight
    stand_in = lookup_for(weight)

    class Proxy(torch.nn.Module):
        def __init__(self):
            super().__init__()
            self.embedding_dim, self.num_embeddings = weight.shape[1], weight.shape[0]

        def forward(self, idx):
            return stand_in(idx)

    parent = model.get_submodule(name.rsplit(".", 1)[0]) if "." in name else model
    setattr(parent, name.rsplit(".", 1)[-1], Proxy())
    return name, weight, stand_in


# ---------------------------------------------------------------- data


def cut_at_turn(ids, mask, max_len, end_id):
    """Cut a lesson longer than max_len at the end of its last whole turn."""
    if len(ids) <= max_len:
        return ids, mask
    last = max((i for i in range(min(max_len, len(ids))) if ids[i] == end_id), default=-1)
    n = last + 1 if last > 0 else max_len
    return ids[:n], mask[:n]


def lesson_samples(tok, path, max_len):
    import data

    lessons, sets = [], {}
    d = os.path.dirname(path)
    if os.path.exists(os.path.join(d, "toolsets.json")):
        sets = json.load(open(os.path.join(d, "toolsets.json")))
    for line in open(path, encoding="utf-8"):
        line = line.strip()
        if line:
            try:
                lessons.append(json.loads(line))
            except json.JSONDecodeError:
                pass
    end = tok.convert_tokens_to_ids("<|im_end|>")
    out = []
    for l in lessons:
        r = data.render(tok, l, sets, 1 << 30)
        if r is None:
            continue
        ids, mask = cut_at_turn(r["ids"], r["mask"], max_len, end)
        if any(mask):
            out.append((ids, mask))
    return out


def anchor_samples(tok, text_files, lesson_files, max_len, length=2048):
    out = []
    for f in text_files:
        ids = tok.encode(open(f, encoding="utf-8").read().replace("\r\n", "\n"), add_special_tokens=False)
        out += [ids[i:i + length] for i in range(0, len(ids) - length + 1, length)]
    for f in lesson_files:
        out += [ids for ids, _ in lesson_samples(tok, f, min(max_len, length))]
    return out


def wiki_train(work):
    f = os.path.join(work, "wiki.train.raw")
    if os.path.exists(f):
        return f
    import io
    import urllib.request
    import zipfile

    say("step", "Fetching wikitext-2 for the plain-text share")
    raw = urllib.request.urlopen(urllib.request.Request(WIKI_ZIP, headers={"User-Agent": "lightsmith-lab/1.0"}), timeout=120).read()
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        name = next(n for n in z.namelist() if n.endswith("wiki.train.raw"))
        open(f, "wb").write(z.read(name))
    return f


# ---------------------------------------------------------------- losses


def lesson_loss(model, ids, mask, device):
    """Mean cross-entropy on the masked (assistant) tokens; logits only where they're needed."""
    import torch

    x = torch.tensor([ids], device=device)
    pos = [i - 1 for i in range(1, len(ids)) if mask[i]]
    if not pos:
        return None, 0
    keep = torch.tensor(pos, device=device)
    logits = model(input_ids=x, logits_to_keep=keep).logits[0].float()
    target = x[0, keep + 1]
    return torch.nn.functional.cross_entropy(logits, target), len(pos)


def stock_odds(model, ids, device):
    import torch

    with torch.no_grad():
        x = torch.tensor([ids], device=device)
        lp = torch.log_softmax(model(input_ids=x).logits[0].float(), dim=-1)
        v, i = lp.topk(TOPK, dim=-1)
        return v.cpu().to(torch.float16), i.cpu().to(torch.int32)


def anchor_kl(model, ids, odds, device):
    """KL from the stock model's top-64 odds (renormalised) to the model's own, averaged over positions."""
    import torch

    x = torch.tensor([ids], device=device)
    lq = torch.log_softmax(model(input_ids=x).logits[0].float(), dim=-1)
    v, i = odds[0].to(device).float(), odds[1].to(device).long()
    lp = v - torch.logsumexp(v, dim=-1, keepdim=True)
    return (lp.exp() * (lp - lq.gather(1, i))).sum(-1).mean()


# ---------------------------------------------------------------- writing


def write_table(path, name, w):
    """The one tensor as safetensors (BF16), streamed so a 41 GB table is never copied whole."""
    import torch

    rows, cols = w.shape
    n = rows * cols * 2
    head = json.dumps({name: {"dtype": "BF16", "shape": [rows, cols], "data_offsets": [0, n]}}).encode()
    head += b" " * ((8 - len(head) % 8) % 8)
    with open(path + ".part", "wb") as f:
        f.write(struct.pack("<Q", len(head)))
        f.write(head)
        step = max(1, (64 << 20) // (cols * 2))
        for r in range(0, rows, step):
            f.write(w[r:r + step].contiguous().view(torch.int16).numpy().tobytes())
    os.replace(path + ".part", path)


def table_tensor(rows, cols, on_disk, work, src):
    """The table as a CPU bfloat16 tensor: in RAM, or a file in the work folder mapped into memory."""
    import torch

    if not on_disk:
        return src.detach().to("cpu", torch.bfloat16).contiguous()
    f = os.path.join(work, "table.bf16")
    t = torch.from_file(f, shared=True, size=rows * cols, dtype=torch.bfloat16).view(rows, cols)
    step = max(1, (64 << 20) // (cols * 2))
    for r in range(0, rows, step):
        t[r:r + step] = src[r:r + step].to(torch.bfloat16)
    return t


# ---------------------------------------------------------------- the run


def run(model, tok, a, device, report):
    """Training on a loaded model. Split from main so the self-test can run it on a tiny model."""
    import torch

    table_holder = {}

    def lookup_for(weight):
        w = table_tensor(weight.shape[0], weight.shape[1], a.table_on_disk, a.work, weight.data)
        table_holder["t"] = SparseTable(w, a.lr, a.pull)
        table_holder["l"] = TableLookup(table_holder["t"], device, weight.dtype)
        return table_holder["l"]

    name, weight, _ = swap_in_table(model, a.table_hf, lookup_for)
    table, lookup = table_holder["t"], table_holder["l"]
    del weight
    say("step", "Freezing the rest of the model in FP8")
    kept = fp8_freeze(model, None, device) if not a.no_fp8 else 0
    model.train(False)
    if hasattr(model, "gradient_checkpointing_enable"):
        try:
            model.gradient_checkpointing_enable(gradient_checkpointing_kwargs={"use_reentrant": False})
        except Exception:
            pass
    report.update({"tableName": name, "tableRows": table.rows, "tableCols": table.cols, "frozenBytes": kept})

    say("step", "Reading the lessons")
    train = lesson_samples(tok, a.lessons, a.max_len)
    val_file = a.val or os.path.join(os.path.dirname(a.lessons), "val.jsonl")
    val = lesson_samples(tok, val_file, a.max_len) if os.path.exists(val_file) else []
    if not train:
        raise SystemExit("No lesson could be read for training.")
    anchor = []
    if a.anchor_share > 0:
        texts = [a.anchor] if a.anchor else [wiki_train(a.work)]
        anchor = anchor_samples(tok, texts, [x for x in a.anchor_lessons.split(",") if x], a.max_len)
    rng = random.Random(a.seed)
    rng.shuffle(train)

    if a.fit_check:
        say("step", "Fit check: one longest-sample step")
        longest = max(train, key=lambda s: len(s[0]))
        if torch.cuda.is_available():
            torch.cuda.reset_peak_memory_stats()
        loss, _ = lesson_loss(model, *longest, device)
        loss.backward()
        lookup.grads()
        peak = torch.cuda.max_memory_allocated() / 2**30 if torch.cuda.is_available() else 0
        report.update({"fitCheck": True, "tokens": len(longest[0]), "peakGiB": round(peak, 2),
                       "summary": [f"One {len(longest[0]):,}-token step fit, peak card memory {peak:.1f} GiB."]})
        return report

    odds = []
    if anchor:
        say("step", f"Working out the stock odds for {len(anchor)} plain-text pieces")
        n_anchor = max(1, round(len(train) * a.anchor_share / max(1e-9, 1 - a.anchor_share)))
        anchor = anchor[: min(len(anchor), n_anchor)]
        odds = [stock_odds(model, ids, device) for ids in anchor]
        lookup.leaves = []

    def val_loss():
        if not val:
            return None
        tot, n = 0.0, 0
        with torch.no_grad():
            for ids, mask in val:
                l, k = lesson_loss(model, ids, mask, device)
                if l is not None:
                    tot += float(l) * k
                    n += k
        lookup.leaves = []
        return tot / max(1, n)

    plan = [("lesson", i) for i in range(len(train))] + [("anchor", i) for i in range(len(anchor))]
    rng.shuffle(plan)
    checks = max(1, len(plan) // 10)
    best = val_loss()
    if best is not None:
        table.keep_best()
    losses, kls, tokens, bad, history, flat = [], [], 0, 0, [], 0
    say("step", f"Training on {len(train)} lessons" + (f" and {len(anchor)} plain-text pieces" if anchor else ""))
    t0 = time.time()
    for n, (kind, i) in enumerate(plan, 1):
        if kind == "lesson":
            ids, mask = train[i]
            loss, k = lesson_loss(model, ids, mask, device)
            if loss is None:
                continue
            tokens += len(ids)
        else:
            loss = anchor_kl(model, anchor[i], odds[i], device)
            tokens += len(anchor[i])
        if not torch.isfinite(loss):
            bad += 1
            lookup.leaves = []
            continue
        loss.backward()
        rows, grad = lookup.grads()
        if rows is not None:
            table.step(rows, grad, min(1.0, n / max(1, a.warmup)))
        (losses if kind == "lesson" else kls).append(float(loss))
        say("progress", f"{0.05 + 0.85 * n / len(plan):.4f}")
        if n % checks == 0 or n == len(plan):
            vl = val_loss()
            history.append({"step": n, "train": round(sum(losses[-checks:]) / max(1, len(losses[-checks:])), 4), "val": vl and round(vl, 4)})
            say("step", f"Check {len(history)}: validation loss {vl:.4f}" if vl is not None else f"Check {len(history)}")
            if vl is not None:
                if best is None or vl < best:
                    best, flat = vl, 0
                    table.keep_best()
                else:
                    flat += 1
                    if flat >= 2:
                        say("step", "Validation loss stopped falling for 2 checks; stopping")
                        break
    table.restore_best()
    report.update({
        "rowsTouched": int(table.n), "rowsChanged1pct": table.changed(0.01), "tokens": tokens, "steps": n,
        "trainLoss": round(sum(losses) / max(1, len(losses)), 4) if losses else None,
        "valLoss": best and round(best, 4), "anchorKl": round(sum(kls) / len(kls), 5) if kls else None,
        "skippedSteps": bad, "minutes": round((time.time() - t0) / 60, 1), "history": history,
    })
    say("step", "Writing the trained table")
    write_table(os.path.join(a.work, "table.safetensors"), TABLE_GGUF, table.w)
    return report


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--full", required=True, help="folder with the BF16 safetensors and the tokenizer")
    ap.add_argument("--gguf", default="", help="the stock GGUF the trained table is written into")
    ap.add_argument("--lessons", required=True)
    ap.add_argument("--val", default="")
    ap.add_argument("--work", required=True)
    ap.add_argument("--out", default="")
    ap.add_argument("--report", required=True)
    ap.add_argument("--anchor-share", type=float, default=0.15)
    ap.add_argument("--anchor", default="", help="plain text file (default wikitext-2 train)")
    ap.add_argument("--anchor-lessons", default="", help="clean lessons also used as plain text, comma separated")
    ap.add_argument("--lr", type=float, default=1e-3)
    ap.add_argument("--pull", type=float, default=1e-4)
    ap.add_argument("--max-len", type=int, default=16384)
    ap.add_argument("--warmup", type=int, default=50)
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--table-hf", default=TABLE_HF, help="pattern for the table's module name in the model")
    ap.add_argument("--table-on-disk", action="store_true", help="map the table from the work folder instead of RAM")
    ap.add_argument("--no-fp8", action="store_true", help="keep the frozen weights in BF16 (small models, tests)")
    ap.add_argument("--fit-check", action="store_true")
    ap.add_argument("--ggml-lib", default="")
    a = ap.parse_args(argv)
    os.makedirs(a.work, exist_ok=True)
    import torch
    from transformers import AutoModelForCausalLM, AutoTokenizer

    report = {"recipe": {k: getattr(a, k) for k in ("anchor_share", "lr", "pull", "max_len", "warmup", "seed")}}
    device = "cuda" if torch.cuda.is_available() else "cpu"
    if device == "cpu" and not a.no_fp8:
        raise SystemExit("No graphics card found. This program needs one (an 80 GB card for Qwen 4 35B).")
    say("step", "Loading the model")
    say("progress", "0.01")
    tok = AutoTokenizer.from_pretrained(a.full, trust_remote_code=True)
    model = AutoModelForCausalLM.from_pretrained(a.full, torch_dtype=torch.bfloat16, device_map="cpu", low_cpu_mem_usage=True, trust_remote_code=True)
    report["family"] = getattr(model.config, "model_type", "")
    run(model, tok, a, device, report)
    if not a.fit_check and a.gguf and a.out:
        import gguf_swap

        say("step", "Writing the table into the stock GGUF")
        swap = os.path.join(a.work, "swap.json")
        gguf_swap.main(["--gguf", a.gguf, "--table", os.path.join(a.work, "table.safetensors"), "--out", a.out, "--report", swap] + (["--ggml-lib", a.ggml_lib] if a.ggml_lib else []))
        s = json.load(open(swap))
        report["swap"] = {k: s[k] for k in ("ok", "type", "othersSame", "othersDiffer", "sameSize")}
    if "summary" not in report:
        report["summary"] = [
            f"{report.get('rowsTouched', 0):,} table rows read by the lessons; {report.get('rowsChanged1pct', 0):,} moved more than 1%.",
            f"Loss {report.get('trainLoss')} on lessons, {report.get('valLoss')} on validation; plain-text KL {report.get('anchorKl')}.",
        ] + ([f"Every other tensor byte-identical to the stock file ({report['swap']['othersSame']})."] if report.get("swap", {}).get("ok") else [])
        report["table"] = {"head": ["Check", "Train loss", "Validation loss"], "rows": [[i + 1, h["train"], h["val"]] for i, h in enumerate(report.get("history", []))]}
    json.dump(report, open(a.report, "w"), indent=1)
    say("progress", "1")
    return 0


if __name__ == "__main__":
    sys.exit(main())
