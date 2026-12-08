#!/usr/bin/env python3
"""Heal a cut Bob: teach it to answer like the full teacher again, on Bob's lessons.

  heal.py --model <cut Bob dir> --lessons <dir with lessons.jsonl + toolsets.json> --teacher teacher.pt --save <healed dir>
  Options: --experts lora|full|frozen  --r 32  --lr 1e-4  --epochs 1  --tokens-per-step 65536  --max-len 8192
           --hours 3 (stop and save in time)  --eval-only (just measure)  --alpha 0.7 (share of the loss from the teacher)
GPT-OSS (14 Nov 2026) heals the same way: family.py picks the model class, data.py the harmony answer mask, lora.py the parts.
Loss = alpha * KL(teacher top-K || student) + (1 - alpha) * cross-entropy on the real next word, over answer tokens only.
Writes <save>/heal-report.json with held-out numbers before and after. Resumable (lora-state.pt every 100 steps).

New ways to learn (13 Nov 2026), every one off unless asked for:
  --pref <dir> --pref-kind orpo|dpo|kto  preference training from right/wrong answers (pref.py; dir from the Lab's make-pairs.mjs).
           orpo is mixed into the heal (one pair every --pref-every lessons); dpo and kto are a short pass after it
           (--pref-hours), measured from the healed Bob. Held-out pairs are measured before and after.
  --onpolicy-frac 0.2 --onpolicy-teacher <dir>  a share of the steps where the student writes and the teacher scores
           every word it wrote (onpolicy.py). Needs the teacher in memory beside the student.

Router settings (16 Nov 2026, from the Hugging Face MoE training handbook, Tazi, von Werra and Wolf, 2026):
  The router always runs in float32 (lora.py). It learns at its own low rate (--router-lr), for Qwen and GPT-OSS alike
  (16 Nov: reading the code suggested the GPT-OSS router fell into the main group, at --lr, five times faster;
  unproven in our lab, as we have yet to test on a real brain. The router gate below checks it before training.)
  --router frozen  keep the router exactly as it came in, so the keep list stays valid; default trainable (as before).
  --route-report   record which experts the held-out lessons pick before and after the heal (--route-lessons of them):
           per-layer MaxVio (busiest expert's load over the mean, minus 1), experts never picked, and the share of picks
           the heal changed. Measure only; it never stops the heal. Off unless asked.
No load-balance (aux) loss is ever added in the heal: the loss above is the whole loss. Balancing is for training
speed on many cards, and on a cut brain it would pull words away from the experts the keep list kept on purpose.
"""
import argparse, json, math, os, random, time
import torch, torch.nn.functional as F
from transformers import AutoTokenizer
import data as D, lora as L, family as FAM
import pref as P, onpolicy as OP, targets as TG

def positions(r):
    m = torch.tensor(r["mask"]); return (m[1:] == 1).nonzero(as_tuple=True)[0]   # pos predicts pos+1

def losses(model, r, teach, alpha, dev):
    ids = torch.tensor(r["ids"], device=dev)[None]
    pos = positions(r).to(dev)
    if len(pos) == 0: return None
    logits = model(input_ids=ids, logits_to_keep=pos, use_cache=False).logits[0].float()
    target = ids[0, pos + 1]
    ce = F.cross_entropy(logits, target)
    kd = torch.zeros((), device=dev)
    if teach is not None and len(teach[0]) == len(pos):
        tid = teach[0].to(dev).long(); tlp = teach[1].to(dev).float()
        t = torch.softmax(tlp, dim=-1)
        s = torch.log_softmax(logits, dim=-1).gather(1, tid)
        kd = (t * (torch.log(t + 1e-9) - s)).sum(-1).mean()
        loss = alpha * kd + (1 - alpha) * ce
    else:
        loss = ce
    return loss, ce.detach(), kd.detach(), len(pos)

@torch.no_grad()
def evaluate(model, rows, teacher, alpha, dev, limit=None):
    model.eval(); tot = {"ce": 0.0, "kd": 0.0, "n": 0, "teacher_ce": 0.0, "teacher_n": 0}
    for r in (rows[:limit] if limit else rows):
        out = losses(model, r, teacher.get(r["id"]), alpha, dev)
        if out is None: continue
        _, ce, kd, n = out
        tot["ce"] += ce.item() * n; tot["kd"] += kd.item() * n; tot["n"] += n
        t = teacher.get(r["id"])
        if t is not None and len(t) > 2 and len(t[2]) == n:
            tot["teacher_ce"] += -t[2].float().sum().item(); tot["teacher_n"] += n
    n = max(tot["n"], 1)
    return {"ce": tot["ce"] / n, "kd": tot["kd"] / n, "answer_tokens": tot["n"],
            "teacher_ce": tot["teacher_ce"] / max(tot["teacher_n"], 1) if tot["teacher_n"] else None}

def route_snapshot(model, rows, dev, limit):
    """Experts picked per MoE layer for the first `limit` rows, as a list (one per row) of [layer][tokens, k] int16."""
    out = []; model.eval()
    try:
        L.ROUTES["on"] = True
        with torch.no_grad():
            for r in rows[:limit]:
                L.ROUTES["picks"] = []
                model(input_ids=torch.tensor(r["ids"], device=dev)[None], use_cache=False, logits_to_keep=1)
                out.append(L.ROUTES["picks"])
    finally:
        L.ROUTES["on"] = False; L.ROUTES["picks"] = []
    return out

def route_stats(snap, n_expert):
    """Per-layer MaxVio and never-picked experts over a snapshot (the handbook's appendix A.1 measures)."""
    if not snap or not snap[0]: return None
    layers = len(snap[0]); vio = []; unused = 0
    for li in range(layers):
        c = torch.zeros(n_expert, dtype=torch.long)
        for row in snap:
            if li < len(row): c += torch.bincount(row[li].reshape(-1).long(), minlength=n_expert)[:n_expert]
        m = c.float().mean().item()
        vio.append(round(c.max().item() / m - 1, 3) if m > 0 else None); unused += int((c == 0).sum())
    ok = [v for v in vio if v is not None]
    return {"layers": layers, "tokens": sum(int(row[0].shape[0]) for row in snap if row), "maxvio_mean": round(sum(ok) / max(len(ok), 1), 3),
            "maxvio_max": max(ok) if ok else None, "maxvio_worst_layer": vio.index(max(ok)) if ok else None, "never_picked": unused, "maxvio_by_layer": vio}

def route_change(a, b):
    """How far the heal moved routing: share of (word, layer) picks with the same expert set, and mean overlap."""
    same = over = n = 0
    for ra, rb in zip(a, b):
        for la, lb in zip(ra, rb):
            if la.shape != lb.shape: continue
            sa, sb = la.long().sort(-1).values, lb.long().sort(-1).values
            same += int((sa == sb).all(-1).sum()); n += la.shape[0]
            over += (la.long()[:, :, None] == lb.long()[:, None, :]).any(-1).float().mean(-1).sum().item()
    return {"same_set": round(same / max(n, 1), 4), "overlap": round(over / max(n, 1), 4), "picks": n}

def n_experts(model):
    c = getattr(model.config, "text_config", model.config)
    return int(getattr(c, "num_experts", None) or getattr(c, "num_local_experts", 0) or 0)

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", required=True); ap.add_argument("--lessons", required=True); ap.add_argument("--teacher", default=None)
    ap.add_argument("--save", default=None); ap.add_argument("--experts", default="lora", choices=["lora", "full", "frozen"])
    ap.add_argument("--r", type=int, default=32); ap.add_argument("--r-experts", type=int, default=8); ap.add_argument("--lr", type=float, default=1e-4); ap.add_argument("--router-lr", type=float, default=2e-5)
    ap.add_argument("--epochs", type=float, default=1.0); ap.add_argument("--tokens-per-step", type=int, default=65536)
    ap.add_argument("--max-len", type=int, default=8192); ap.add_argument("--hours", type=float, default=3.0)
    ap.add_argument("--alpha", type=float, default=0.7); ap.add_argument("--eval-only", action="store_true")
    ap.add_argument("--eval-lessons", type=int, default=150); ap.add_argument("--cache", default="lessons-tok.pt"); ap.add_argument("--general", default=None); ap.add_argument("--general-tokens", type=int, default=0)
    ap.add_argument("--report", default=None); ap.add_argument("--seed", type=int, default=1); ap.add_argument("--device", default="cuda")
    ap.add_argument("--pref", default=None); ap.add_argument("--pref-kind", default="orpo", choices=["orpo", "dpo", "kto"])
    ap.add_argument("--pref-beta", type=float, default=0.1); ap.add_argument("--pref-every", type=int, default=4)
    ap.add_argument("--pref-hours", type=float, default=0.5); ap.add_argument("--pref-lr", type=float, default=None)
    ap.add_argument("--targets", default=None, help="several training targets: JSON or a file, {name: {jobs: [...], weight: w}} (targets.py)")
    ap.add_argument("--onpolicy-frac", type=float, default=0.0); ap.add_argument("--onpolicy-teacher", default=None)
    ap.add_argument("--router", default="trainable", choices=["trainable", "frozen"])
    ap.add_argument("--route-report", action="store_true"); ap.add_argument("--route-lessons", type=int, default=40)
    ap.add_argument("--spread", action="store_true", help="lay the model over every card on this machine (Lightsmith, 7 Dec 2026: training every weight of a model too big for one card); one card: no change")
    # Lightsmith, 8 Dec 2026 (Models' Ergo numbers): the shared expert's own rank, the warm-up and where the rate ends, and
    # the 4-bit frozen experts (QLoRA-style) for an Ergo cut too big for a BF16 heal on one machine. Defaults: as before.
    ap.add_argument("--r-shared", type=int, default=None, help="LoRA rank of the shared expert (default: --r)")
    ap.add_argument("--warmup", type=int, default=0, help="warm-up steps (0: a twentieth of the steps, at least 5, as before)")
    ap.add_argument("--lr-floor", type=float, default=0.1, help="where the cosine ends, as a share of the rate (0: down to nothing)")
    ap.add_argument("--experts4", action="store_true", help="Ergo: routed experts frozen in 4 bits, LoRA beside them; saved as the original BF16 experts plus the LoRA")
    ap.add_argument("--onpolicy-new", type=int, default=256); ap.add_argument("--onpolicy-temp", type=float, default=1.0); ap.add_argument("--onpolicy-top", type=int, default=32)
    a = ap.parse_args()
    if a.onpolicy_frac > 0 and not a.onpolicy_teacher: ap.error("--onpolicy-frac needs --onpolicy-teacher <the teacher's folder>")
    random.seed(a.seed); torch.manual_seed(a.seed)
    dev = a.device
    tok = AutoTokenizer.from_pretrained(a.model)
    data = D.build_all(tok, a.lessons, a.max_len, a.cache, a.general, a.general_tokens)
    teacher = torch.load(a.teacher) if a.teacher and os.path.exists(a.teacher) else {}
    print(f"teacher data for {len(teacher)} lessons")
    pref = P.build(tok, a.pref, a.max_len) if a.pref else None
    if pref is not None and not (pref["pairs"]["train"] or pref["kto"]["train"]): print("preference folder has nothing to train on: off"); pref = None
    t0 = time.time()
    spread = bool(a.spread and dev == "cuda" and torch.cuda.device_count() > 1)
    if a.experts4:
        import ergo as ERGO
        if FAM.family(a.model) != FAM.ERGO: raise SystemExit("--experts4 is built for Ergo only")
        if a.experts == "full": raise SystemExit("--experts4 freezes the experts: use --experts lora or frozen")
        cards = [f"cuda:{i}" for i in range(torch.cuda.device_count())] if dev == "cuda" else None
        model = ERGO.load_4bit(a.model, cards)
        spread = bool(cards and len(cards) > 1)
        print(f"Ergo: routed experts frozen in 4 bits over {len(cards) if cards else 0} cards (QLoRA-style)", flush=True)
    elif spread:
        # Weights take about a third of what training every weight needs (bf16 weights and gradients, 8-bit AdamW, headroom),
        # so each card is filled to that share; the first card holds a little less for the words and the scores.
        # Each card also gets at least an even share of the weights (their files, BF16; MXFP4 experts unpack to about 4x),
        # so the whole model always lands on the cards and never spills to the processor.
        # Ergo LoRA (Lightsmith, 7 Dec 2026): only the small new parts train, so the weights may take most of each card
        share = float(os.environ.get("FORGE_SPREAD_SHARE", "0.3" if a.experts == "full" else "0.75"))
        n = torch.cuda.device_count()
        size = sum(os.path.getsize(os.path.join(a.model, f)) for f in os.listdir(a.model) if f.endswith(".safetensors"))
        if FAM.is_mxfp4(FAM.read_config(a.model)): size *= 3.5
        even = 1.15 * size / n
        mm = {i: f"{max(1, int(max(torch.cuda.get_device_properties(i).total_memory * share * (0.8 if i == 0 else 1.0), even) / 2**30))}GiB" for i in range(n)}
        print(f"spreading the model over {n} cards ({', '.join(f'{k}: {v}' for k, v in mm.items())} of weights each)", flush=True)
        model = FAM.load(a.model, "auto", max_memory=mm)
    else:
        if a.spread: print("--spread: this machine has one card, so the model stays on it", flush=True)
        model = FAM.load(a.model, dev)
    print(f"brain family: {FAM.family(a.model)}", flush=True)
    model.config.use_cache = False
    print(f"model loaded in {time.time() - t0:.0f}s, {(torch.cuda.memory_allocated() / 1e9) if dev == "cuda" else 0:.1f} GB")
    report = {"model": a.model, "experts": a.experts, "args": vars(a)}
    tests = {"lessons": [r for r in data["test"] if not r.get("general")], "general": [r for r in data["test"] if r.get("general")]}
    targets = TG.parse(a.targets); jobs = TG.job_map(a.lessons) if targets else {}
    if targets:  # each target's held-out lessons measured on their own too, so a gain on one cannot hide a loss on another
        for k, v in TG.split(data["test"], jobs, targets).items(): tests[f"target:{k}"] = v
        report["targets"] = {k: {"jobs": sorted(t["jobs"]), "weight": t["weight"]} for k, t in targets.items()}
        print("targets:", {k: len(v) for k, v in tests.items()}, flush=True)
    score = lambda: {k: evaluate(model, v, teacher, a.alpha, dev, a.eval_lessons) for k, v in tests.items() if v}
    report["before"] = score()
    print("held-out before:", report["before"], flush=True)
    if pref is not None:
        report["pref_before"] = P.evaluate(model, pref, dev); print("held-out pairs before:", report["pref_before"], flush=True)
    rp = a.report or os.path.join(a.save or ".", "heal-report.json")
    if a.eval_only:
        os.makedirs(os.path.dirname(rp) or ".", exist_ok=True); json.dump(report, open(rp, "w"), indent=1); return

    params = L.attach(model, r=a.r, experts=a.experts, r_experts=a.r_experts, router=a.router == "trainable", spread=spread, r_shared=a.r_shared)
    # the router's own low rate: Qwen's mlp.gate, and GPT-OSS's mlp.router with its bias (16 Nov: before, GPT-OSS's fell into the main group)
    router = [p for _, p in L.router_params(model)]
    # 16 Nov gate: a trainable router must have every router tensor in the low-rate group, or the heal stops before
    # training (exit 86, like the smoke gates). The GPT-OSS router missing from this group is a finding from reading the
    # code and a tiny-model test; this check is what proves it on the real brain, in the run's first minutes.
    want = L.router_count_expected(model) if a.router == "trainable" else 0
    print(f"router group: {len(router)} tensors at lr {a.router_lr} (expected {want}), router {a.router}, float32", flush=True)
    if len(router) != want:
        print(f"ROUTER GATE FAILED: {len(router)} router tensors found, {want} expected; stopping before any training", flush=True); raise SystemExit(86)
    rest = [p for p in params if not any(p is q for q in router)]
    groups = [{"params": rest, "lr": a.lr}] + ([{"params": router, "lr": a.router_lr}] if router else [])
    report["router"] = {"mode": a.router, "dtype": "float32", "lr": a.router_lr if router else 0, "tensors": len(router), "expected": want, "gate": "passed"}
    route_before = None
    if a.route_report:
        try:
            route_before = route_snapshot(model, tests["lessons"] or data["test"], dev, a.route_lessons)
            report["routing"] = {"before": route_stats(route_before, n_experts(model))}; print("routing before:", {k: v for k, v in report["routing"]["before"].items() if k != "maxvio_by_layer"}, flush=True)
        except Exception as e:
            print(f"routing record skipped ({str(e)[:80]}); the heal goes on", flush=True); route_before = None
    opt = None
    if a.experts == "full":
        try:
            import bitsandbytes as bnb; opt = bnb.optim.AdamW8bit(groups, weight_decay=0.0); print("8-bit AdamW")
        except Exception as e: print(f"bitsandbytes not usable ({str(e)[:60]}), plain AdamW")
    if opt is None: opt = torch.optim.AdamW(groups, weight_decay=0.0, betas=(0.9, 0.95))
    live_teacher = None
    if a.onpolicy_frac > 0:
        live_teacher = FAM.load(a.onpolicy_teacher, dev, teacher=True).eval()
        for p_ in live_teacher.parameters(): p_.requires_grad_(False)
        print(f"on-policy: teacher loaded beside the student for {a.onpolicy_frac:.0%} of the steps", flush=True)
    stops = FAM.stop_ids(tok)
    op_stats = {"steps": 0, "words": 0, "kd": 0.0}; pref_stats = {"pairs": 0, "won": 0}; lessons_done = 0
    model.gradient_checkpointing_enable(gradient_checkpointing_kwargs={"use_reentrant": False})
    model.enable_input_require_grads()
    model.train()

    rows = data["train"]; tokens_total = sum(len(r["ids"]) for r in rows)
    if targets: tokens_total = sum(len(rows[i]["ids"]) for i in TG.weighted_order(rows, jobs, targets, random.Random(a.seed)))  # the mix sets the pass's length
    steps_total = max(1, int(a.epochs * tokens_total / a.tokens_per_step))
    warm = a.warmup or max(5, steps_total // 20)
    floor = min(max(a.lr_floor, 0.0), 1.0)
    sched = lambda s: min(1.0, (s + 1) / warm) * (0.5 * (1 + math.cos(math.pi * min(1.0, s / steps_total))) * (1 - floor) + floor)
    state_path = os.path.join(a.save or ".", "lora-state.pt"); step = 0; ptr = 0
    if os.path.exists(state_path):
        st = torch.load(state_path); L.load_trainable(model, st["params"]); opt.load_state_dict(st["opt"]); step = st["step"]; ptr = st.get("ptr", 0)
        print(f"resumed at step {step}")
    os.makedirs(a.save or ".", exist_ok=True)
    print(f"training: {steps_total} steps of ~{a.tokens_per_step} tokens, {len(rows)} lessons/epoch, stop after {a.hours} h", flush=True)
    deadline = time.time() + a.hours * 3600; t0 = time.time(); seen = 0
    order = TG.weighted_order(rows, jobs, targets, random) if targets else list(range(len(rows)))
    if not targets: random.shuffle(order)
    acc_tok = 0; acc = {"loss": 0.0, "ce": 0.0, "kd": 0.0, "n": 0}
    skipped_oom = 0; cap = a.max_len
    while step < steps_total and time.time() < deadline:
        r = rows[order[ptr % len(order)]]; ptr += 1
        if len(r["ids"]) > cap:  # after an out-of-memory, long lessons are shortened instead of skipped forever
            t = teacher.get(r["id"]); keep = sum(r["mask"][1:cap])
            r = {**r, "ids": r["ids"][:cap], "mask": r["mask"][:cap]}
            if t is not None: teacher = {**teacher, r["id"]: tuple(x[:keep] for x in t)}
        try:
            if live_teacher is not None and not r.get("general") and random.random() < a.onpolicy_frac:
                got = OP.step_loss(model, live_teacher, r, dev, a.onpolicy_new, a.onpolicy_temp, a.onpolicy_top, stops)
                if got is None: continue
                loss, n = got; ce = kd = loss.detach()
                op_stats["steps"] += 1; op_stats["words"] += n; op_stats["kd"] += kd.item() * n
            else:
                out = losses(model, r, teacher.get(r["id"]), a.alpha, dev)
                if out is None: continue
                loss, ce, kd, n = out
            (loss * len(r["ids"]) / a.tokens_per_step).backward()
            lessons_done += 1
            if pref is not None and a.pref_kind == "orpo" and pref["pairs"]["train"] and lessons_done % a.pref_every == 0:
                pr = pref["pairs"]["train"][random.randrange(len(pref["pairs"]["train"]))]
                pl, ratio, _ = P.pair_step(model, pr, "orpo", a.pref_beta, dev)
                (pl * (len(pr["chosen"]["ids"]) + len(pr["rejected"]["ids"])) / a.tokens_per_step).backward()
                pref_stats["pairs"] += 1; pref_stats["won"] += int(ratio.item() > 0)
        except torch.OutOfMemoryError:
            skipped_oom += 1; opt.zero_grad(set_to_none=True); torch.cuda.empty_cache() if dev == "cuda" else None
            if skipped_oom >= 3 and cap > 1024: cap //= 2; print(f"out of memory 3 times: lessons now cut to {cap} tokens")
            print(f"out of memory on a {len(r['ids'])}-token lesson, skipped"); continue
        acc_tok += len(r["ids"]); seen += len(r["ids"])
        acc["loss"] += loss.item() * n; acc["ce"] += ce.item() * n; acc["kd"] += kd.item() * n; acc["n"] += n
        if acc_tok >= a.tokens_per_step:
            torch.nn.utils.clip_grad_norm_(params, 1.0)
            for g, base in zip(opt.param_groups, (a.lr, a.router_lr)): g["lr"] = base * sched(step)  # one group when the router is frozen
            opt.step(); opt.zero_grad(set_to_none=True); step += 1; acc_tok = 0
            if step % 10 == 0 or step == 1:
                n = max(acc["n"], 1); el = time.time() - t0
                print(f"step {step}/{steps_total} loss {acc['loss'] / n:.3f} ce {acc['ce'] / n:.3f} kd {acc['kd'] / n:.3f} "
                      f"{seen / el:.0f} tok/s, {el / 60:.0f} min, {(torch.cuda.max_memory_allocated() / 1e9) if dev == "cuda" else 0:.0f} GB", flush=True)
                acc = {"loss": 0.0, "ce": 0.0, "kd": 0.0, "n": 0}
            if step % 100 == 0:
                torch.save({"params": L.trainable_state(model), "opt": opt.state_dict(), "step": step, "ptr": ptr}, state_path)
    if pref is not None and a.pref_kind in ("dpo", "kto"):  # after the heal: the healed Bob is the reference, then pairs move it
        print(f"{a.pref_kind}: {a.pref_hours} h pass from the healed Bob", flush=True)
        report["pref_stage"] = P.stage(model, opt, params, pref, a.pref_kind, a.pref_beta, dev, a.pref_hours, a.pref_lr or a.lr * 0.5)
    if pref is not None:
        report["pref_mixed"] = pref_stats
        report["pref_after"] = P.evaluate(model, pref, dev); print("held-out pairs after:", report["pref_after"], flush=True)
    if live_teacher is not None:
        report["onpolicy"] = {**op_stats, "kd": op_stats["kd"] / max(op_stats["words"], 1)}
        del live_teacher; torch.cuda.empty_cache() if dev == "cuda" else None
    report["steps"] = step; report["planned_steps"] = steps_total; report["tokens_seen"] = seen; report["minutes"] = (time.time() - t0) / 60; report["oom_skipped"] = skipped_oom
    report["after"] = score()
    if targets: report["no_target_worse"] = TG.no_target_worse({k: v for k, v in report["before"].items() if k.startswith("target:")}, report["after"], "ce", higher_better=False, slack=0.01)
    print("held-out after:", report["after"], flush=True)
    if route_before is not None:
        try:
            route_after = route_snapshot(model, tests["lessons"] or data["test"], dev, a.route_lessons)
            report["routing"]["after"] = route_stats(route_after, n_experts(model)); report["routing"]["change"] = route_change(route_before, route_after)
            print("routing after:", {k: v for k, v in report["routing"]["after"].items() if k != "maxvio_by_layer"}, "change:", report["routing"]["change"], flush=True)
        except Exception as e:
            print(f"routing record after skipped ({str(e)[:80]})", flush=True)
    if a.save:  # the small adapter alone (LoRA + router): with the keep list it rebuilds this healed Bob from the teacher, no volume needed
        torch.save({"params": L.trainable_state(model), "step": step, "r": a.r, "r_experts": a.r_experts, "experts": a.experts}, os.path.join(a.save, "adapter.pt"))
    L.merge_all(model)
    if a.save and a.experts4:  # the original BF16 experts plus the LoRA, streamed from the files the heal started from
        ERGO.save_healed(model, a.model, a.save); tok.save_pretrained(a.save)
        if os.path.exists(state_path): os.remove(state_path)
    elif a.save:
        model.save_pretrained(a.save, safe_serialization=True, max_shard_size="4GB"); tok.save_pretrained(a.save); FAM.clean_saved(a.save)
        for fn in ("bob-keep.json", "preprocessor_config.json", "chat_template.jinja", "generation_config.json"):
            src = os.path.join(a.model, fn)
            if os.path.exists(src) and not os.path.exists(os.path.join(a.save, fn)):
                import shutil; shutil.copy(src, os.path.join(a.save, fn))
        if os.path.exists(state_path): os.remove(state_path)
        print(f"saved healed model to {a.save}")
    json.dump(report, open(rp, "w"), indent=1)

if __name__ == "__main__":
    main()
