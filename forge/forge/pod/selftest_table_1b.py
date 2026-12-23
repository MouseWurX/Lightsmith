#!/usr/bin/env python3
"""CPU self-test for word-table model 1b (table_1b.py, ple2_fit.py, gguf_add.py): no engine, no model download.

A tiny qwen4exp-shaped GGUF stands in for the student and the teacher, and a fake engine stands in for Lamplight's
llama-perplexity and llama-act-dump: its stream is a fixed walk over the layers, the teacher's adds what a hidden
trigram table knows, and the student's file adds what its ple2 tensors say (read back with the same slot formula).
The test checks the Latin mask, the slot formula, the GGUF keys and tensors, and that the fit closes most of the gap.

    python3 selftest_table_1b.py
"""
import json
import os
import shlex
import shutil
import sys
import tempfile
import types

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import table_1b as tb  # noqa: E402

D, W, ROWS, LAYERS, PLE = 64, 32, 4000, 6, [1]  # one PLE layer, as Qwen 4 35B has; ple2 adds at its own list
PLE2 = [1, 2, 3, 4]  # "auto": layers 1 up, but the MTP block (5)
CHARS = [chr(c) for c in range(32, 127)] + ["\n"]
FAILS = []


def check(ok, what):
    print(("ok   " if ok else "FAIL ") + what, flush=True)
    if not ok:
        FAILS.append(what)


def tokens():
    # byte-level BPE text, as Qwen's vocab is written: "Ġ" is a space, "Ċ" a newline
    toks = ["Ġ" if c == " " else "Ċ" if c == "\n" else c for c in CHARS]
    return toks + ["Ã©", "ä¸Ń", "<|endoftext|>"]


def write_model(path):
    import gguf

    w = gguf.GGUFWriter(path, "qwen4exp")
    w.add_uint32("qwen4exp.embedding_length", D)
    w.add_uint32("qwen4exp.block_count", LAYERS)
    w.add_array("qwen4exp.ple.layers", PLE)
    t = tokens()
    w.add_token_list(t)
    w.add_token_types([1] * (len(t) - 1) + [3])
    w.add_eos_token_id(len(t) - 1)
    rng = np.random.default_rng(5)
    w.add_tensor("per_layer_token_embd.weight", rng.standard_normal((ROWS, W)).astype(np.float32))
    w.add_tensor("token_embd.weight", rng.standard_normal((len(t), D)).astype(np.float32))
    w.add_tensor("blk.5.nextn.eh_proj.weight", np.zeros((D, 2 * D), np.float32))
    w.write_header_to_file()
    w.write_kv_data_to_file()
    w.write_tensors_to_file()
    w.close()


def tok(text):
    return [CHARS.index(c) if c in CHARS else 0 for c in text]


class Fake:
    """llama-perplexity and llama-act-dump on the tiny files."""

    def __init__(self, teacher):
        self.teacher = teacher
        rng = np.random.default_rng(9)
        self.E = rng.standard_normal((len(tokens()), D)).astype(np.float32)
        self.step = {l: rng.standard_normal((len(tokens()), D)).astype(np.float32) * 0.3 for l in range(LAYERS)}
        self.know = rng.standard_normal((257, D)).astype(np.float32)  # what the teacher knows per trigram bucket
        self.counted = 0

    def streams(self, model, ids, layers):
        import gguf

        ids = np.asarray(ids)
        x = self.E[ids].copy()
        add = {}
        if model == self.teacher:
            tri = (ids * 31 + np.r_[0, ids[:-1]] * 7 + np.r_[0, 0, ids[:-2]]) % 257
            whole = np.arange(len(ids)) >= 2
            for l in PLE2:
                add[l] = self.know[tri] * whole[:, None] * (0.5 + 0.1 * l)
        else:
            r = gguf.GGUFReader(model)
            f = r.fields
            if "qwen4exp.ple2.n_heads" in f:
                ten = {t.name: np.array(t.data) for t in r.tensors}
                mult = [int(v) for v in f["qwen4exp.ple2.layer_multipliers"].contents()]
                hs = [int(v) for v in f["qwen4exp.ple2.head_slots"].contents()]
                sl = tb.slots(ids, ten[tb.MASK], mult, hs)
                if tb.OWN in ten:  # ple2's own table: the slot is the row
                    t_own = next(t for t in r.tensors if t.name == tb.OWN)
                    table = gguf.quants.dequantize(t_own.data, t_own.tensor_type).reshape(-1, W)
                    rows = np.maximum(sl, 0)
                else:
                    table = ten["per_layer_token_embd.weight"]
                    rows = np.where(sl >= 0, ten[tb.ROWS][np.maximum(sl, 0)], 0)
                e = table[rows] * (sl >= 0)[..., None]
                e = e.reshape(len(ids), -1)
                lay = [int(v) for v in f["qwen4exp.ple2.layers"].contents()]
                for l in lay:
                    add[l] = (e @ ten[tb.proj_name(l)].T) * ten[tb.gate_name(l)]
        out = {}
        for l in range(LAYERS):
            if l in layers:  # layer_inp: the stream entering layer l, before its ple2 add (--act-at in)
                out[l] = x.copy()
            x = x + add.get(l, 0) + self.step[l][ids]
        if LAYERS in layers:  # the stream after the last layer
            out[LAYERS] = x.copy()
        return out

    def count(self, model, text, out):
        rows = np.zeros(ROWS, "<u4")
        rows[: ROWS // 4] = 3  # a quarter of the table is read by Latin text; the rest is free
        rows.tofile(out)
        return rows

    def _final(self, model, text):
        ids = tok(open(text, encoding="utf-8").read())[:4000]
        return self.streams(model, ids, [LAYERS])[LAYERS]

    def kld_base(self, model, text, base):
        with open(base, "wb") as fh:  # at the exact path, as llama-perplexity writes it (a resumed job looks for it)
            np.save(fh, self._final(model, text))

    def kld(self, model, text, base):
        with open(base, "rb") as fh:
            return float(((self._final(model, text) - np.load(fh)) ** 2).mean())

    stop_at = None  # a pretend time limit: the first dump that reads this layer stops the job

    stop_dumps = None  # a pretend time limit after this many dumps (partway through a block)

    def dump(self, model, prompts, layers, out, act_max):
        if self.stop_at is not None and self.stop_at in layers:
            raise SystemExit("time limit")
        self.dumps = getattr(self, "dumps", 0) + 1
        if self.stop_dumps is not None and self.dumps > self.stop_dumps:
            raise SystemExit("time limit")
        os.makedirs(out, exist_ok=True)
        allids, idx = [], []
        for i, line in enumerate(open(prompts, encoding="utf-8")):
            t = line.rstrip("\n").replace("\\n", "\n").replace("\\\\", "\\")
            ids = tok(t)[:act_max]
            idx.append({"p": i, "n": len(ids), "ids": ids})
            allids.append(ids)
        st = {l: [] for l in layers}
        for ids in allids:
            for l, v in self.streams(model, ids, layers).items():
                st[l].append(v)
        for l in layers:
            np.concatenate(st[l]).astype(np.float16).tofile(os.path.join(out, f"layer-{l}.f16"))
        open(os.path.join(out, "index.jsonl"), "w").write("\n".join(json.dumps(x) for x in idx))
        json.dump({"n_embd": D, "dtype": "f16"}, open(os.path.join(out, "info.json"), "w"))
        return tb.read_dump(out, layers)


def test_mask():
    m = tb.latin_mask(tokens(), [1] * (len(tokens()) - 1) + [3], len(tokens()) - 1)
    t = tokens()
    check(m[t.index("Ġ")] == 1 and m[t.index("a")] == 1, "spaces and letters are Latin")
    check(m[t.index("Ã©")] == 1, "e acute is Latin")
    check(m[t.index("ä¸Ń")] == 0, "a Chinese character is not")
    check(m[-1] == 0, "the end-of-text mark is not")


def test_slots():
    mask = np.ones(10, np.int8)
    mask[3] = 0
    mult = tb.multipliers(3, 0)
    ids = [1, 2, 4, 5, 3, 6, 7, 8]
    s = tb.slots(ids, mask, mult, [11, 13])
    check((s[:2] == -1).all(), "the first two tokens have no whole window")
    check((s[4:7] == -1).all(), "a non-Latin token cuts three windows")
    want = (4 * mult[0] ^ 2 * mult[1] ^ 1 * mult[2]) & (2**64 - 1)  # token 2's window: itself (4), then 2, then 1
    check(s[2, 0] == want % 11 and s[2, 1] == want % 13 + 11, "the slot matches Lamplight's formula (shared hash, per-head modulus and offset)")


def test_run(tmp, cache_gb=64, slots=0, table="freed", stop_after=None, pick_by="kld", stop_dumps=None):
    import gguf

    st, te = os.path.join(tmp, "student.gguf"), os.path.join(tmp, "teacher.gguf")
    write_model(st)
    shutil.copy(st, te)
    rng = np.random.default_rng(3)
    words = ["the", "cat", "sat", "on", "a", "mat", "and", "ran", "far", "away", "dog", "ate"]
    les = os.path.join(tmp, "lessons.jsonl")
    with open(les, "w") as fh:
        for _ in range(600):
            fh.write(json.dumps({"messages": [{"role": "user", "content": " ".join(rng.choice(words, 40))}]}) + "\n")
    cnt = os.path.join(tmp, "count.txt")
    open(cnt, "w").write(" ".join(rng.choice(words, 3000)))
    dev, held_out, jobs_cmd = os.path.join(tmp, "dev-jobs.jsonl"), os.path.join(tmp, "jobs.jsonl"), ""
    if pick_by == "jobs":
        open(dev, "w").write("".join(json.dumps({"id": f"dev-{i}", "seed": 100 + i}) + "\n" for i in range(4)))
        open(held_out, "w").write("".join(json.dumps({"id": f"job-{i}", "seed": i}) + "\n" for i in range(4)))
        # a pretend job runner: passes peak at gate 0.5 and are level from 0.5 to 1, so the tie goes to 0.5
        runner = os.path.join(tmp, "fake_jobs.py")
        import gguf
        gpath = os.path.dirname(os.path.dirname(os.path.abspath(gguf.__file__)))
        open(runner, "w").write(f"import sys, json\nsys.path.insert(0, {gpath!r})\nimport gguf\n"
                                "g = [t for t in gguf.GGUFReader(sys.argv[1]).tensors if t.name.endswith('ple2_gate.weight')][0]\n"
                                "al = float(g.data[0])\n"
                                "json.dump({'passed': 1 if al < 0.5 else 3, 'run': 4}, open(sys.argv[3], 'w'))\n")
        q = (lambda x: '"' + x + '"') if os.name == "nt" else shlex.quote  # as job_passes quotes: cmd.exe or sh
        jobs_cmd = f"{q(sys.executable)} {q(runner)} {{model}} {{jobs}} {{out}}"
    work = os.path.join(tmp, "work")
    out = os.path.join(tmp, "out", "taught.gguf")
    rep = os.path.join(tmp, "report.json")
    a = types.SimpleNamespace(student=st, teacher=te, count_text=cnt, lessons=les, tokens=40000, blocks=2, rounds=3, row_ridge=1e-2, proj_ridge=1e-3,
                              alphas="0,0.5,1", free_bar=0.02, work=work, out=out, report=rep, heads=2, ngram=3, slots=slots, chunk=4096, act_max=128,
                              held=0.1, ctx=512, cache_gb=cache_gb, ple2_layers="auto", counts="", table=table, table_type="Q8_0", plain_bytes=100_000, engine_args="", teacher_args="", ggml_lib="", seed=0,
                              pick_by=pick_by, dev_jobs=dev, held_out_jobs=held_out if pick_by == "jobs" else "", jobs_cmd=jobs_cmd)
    if stop_after is not None:  # a first job stops partway, the second goes on from what the first fitted
        fake = Fake(te)
        fake.stop_at = stop_after
        try:
            tb.run(a, fake)
        except SystemExit:
            pass
        saved = json.load(open(os.path.join(work, "state.json")))
        check(len(saved.get("blocks", [])) == 1, "the stopped job saved its first block")
    if stop_dumps is not None:  # stopped inside the first block, after some of its targets were cached
        fake = Fake(te)
        fake.stop_dumps = stop_dumps
        try:
            tb.run(a, fake)
        except SystemExit:
            pass
        saved = json.load(open(os.path.join(work, "state.json")))
        kept = [x for x in os.listdir(os.path.join(work, "block-0")) if x.endswith(".npz")]
        check(not saved.get("blocks") and kept and not any(".part" in x for x in kept), "a job stopped inside block 1 leaves whole cached chunks and no block")
    r = tb.run(a, Fake(te))
    if stop_dumps is not None:
        check(len(r["blocks"]) == 2, "the next job goes on inside block 1 from the cached chunks")
    if stop_after is not None:
        check(len(r["blocks"]) == 2 and not os.path.exists(os.path.join(work, "state.json")), "the next job fitted the rest and cleared the state")
    print("     " + "\n     ".join(r["summary"]))
    check(os.path.exists(out), "the taught file is written")
    rd = gguf.GGUFReader(out)
    f = rd.fields
    check(int(f["qwen4exp.ple2.n_heads"].contents()) == 2 and int(f["qwen4exp.ple2.ngram_size"].contents()) == 3, "n_heads and ngram_size are uint32 keys")
    check(f["qwen4exp.ple2.head_slots"].types == [gguf.GGUFValueType.ARRAY, gguf.GGUFValueType.UINT64], "head_slots is a uint64 array")
    check(f["qwen4exp.ple2.layer_multipliers"].types[-1] == gguf.GGUFValueType.UINT64, "layer_multipliers is a uint64 array")
    ten = {t.name: t for t in rd.tensors}
    if table == "own":
        check(tb.ROWS not in ten and ten[tb.OWN].tensor_type == gguf.GGMLQuantizationType.Q8_0 and list(ten[tb.OWN].shape) == [W, 2 * slots], "own table: Q8_0, {128-like width, slots} in ggml order, no rows map")
        check(ten[tb.MASK].tensor_type == gguf.GGMLQuantizationType.I8, "mask I8")
        check(all(ten[tb.gate_name(l)].tensor_type == gguf.GGMLQuantizationType.F32 for l in PLE2), "gates are F32")
        sw = {t.name: np.array(t.data) for t in gguf.GGUFReader(st).tensors}
        check(np.array_equal(sw["per_layer_token_embd.weight"], np.array(ten["per_layer_token_embd.weight"].data)), "the word table is untouched")
        check("cost" not in r.get("freed", {}), "no free bar with an own table")
    else:
        check(ten[tb.ROWS].tensor_type == gguf.GGMLQuantizationType.I32 and ten[tb.MASK].tensor_type == gguf.GGMLQuantizationType.I8, "rows map I32, mask I8")
        check(all(ten[tb.gate_name(l)].tensor_type == gguf.GGMLQuantizationType.F32 for l in PLE2), "gates are F32")
        check(list(ten[tb.proj_name(PLE2[0])].shape) == [W * 2, D], "proj is {head width x heads, n_embd} in ggml order")
        check(tb.proj_name(0) not in ten and tb.proj_name(5) not in ten, "no ple2 tensors on layer 0 or the MTP block")
        check([int(v) for v in f["qwen4exp.ple2.layers"].contents()] == PLE2 and f["qwen4exp.ple2.layers"].types[-1] == gguf.GGUFValueType.UINT32, "ple2.layers lists layers 1 up, but MTP, as uint32")
        rows = np.array(ten[tb.ROWS].data)
        check((rows >= ROWS // 4).all() and len(set(rows.tolist())) == len(rows), "every slot maps to its own freed row")
        check(len(rows) == (2 * slots if slots else 2 * ((ROWS - ROWS // 4) // 2)), "slots per head as asked (only those rows are hidden)")
        stock = gguf.GGUFReader(st)
        sw = {t.name: np.array(t.data) for t in stock.tensors}
        tw = np.array(ten["per_layer_token_embd.weight"].data)
        check(np.array_equal(sw["token_embd.weight"], np.array(ten["token_embd.weight"].data)), "other tensors keep their values")
        check(np.array_equal(sw["per_layer_token_embd.weight"][: ROWS // 4], tw[: ROWS // 4]), "rows the count text reads are untouched")
        check(r["freed"]["cost"] <= 0.02, "dropping the freed rows is under the bar")
        check(set(r["freed"]["costs"]) == {"held", "plain"}, "the free bar is measured on held lessons and plain text")
    drop = 1 - r["fitted"]["heldKld"] / r["stock"]["heldKld"]
    check(drop >= 0.2, f"the fit closes the gap to the teacher on the judging half ({drop:.0%} lower drift)")
    check("kept" not in r and all("bar" not in x for x in r["summary"]), "drift is logged, not a verdict")
    check(r["alpha"] > 0, "a gate above 0 is picked")
    if pick_by == "jobs":
        check(r["alpha"] == 0.5 and all("passed" in x and "tuneKld" in x for x in r["sweep"]), "the gate is picked by dev-job passes, ties to the smaller scale, drift logged")
        check(r["table"]["head"][1] == "Dev jobs passed", "the report shows dev-job passes per gate")


def test_dev_guard(tmp):
    held = os.path.join(tmp, "jobs.jsonl")
    open(held, "w").write(json.dumps({"seed": 1, "id": "a"}) + "\n")
    dev = os.path.join(tmp, "dev.jsonl")
    open(dev, "w").write(json.dumps({"id": "a", "seed": 1}) + "\n")  # the same job, keys in another order
    a = types.SimpleNamespace(dev_jobs=dev, held_out_jobs=held, jobs_cmd="x")
    try:
        tb.check_dev_jobs(a)
        check(False, "a dev job that is also a held-out job stops the run")
    except SystemExit as e:
        check("also held-out" in str(e), "a dev job that is also a held-out job stops the run")
    a.dev_jobs = os.path.join(tmp, "held-out-dev.jsonl")
    open(a.dev_jobs, "w").write(json.dumps({"id": "b"}) + "\n")
    try:
        tb.check_dev_jobs(a)
        check(False, "a file named like the held-out set is refused")
    except SystemExit as e:
        check("looks like the held-out" in str(e), "a file named like the held-out set is refused")


if __name__ == "__main__":
    test_mask()
    test_slots()
    tmp = tempfile.mkdtemp()
    try:
        test_run(tmp)
        print("-- again, reading the dumps again on every pass (no cache), 1000 slots per head")
        shutil.rmtree(tmp, ignore_errors=True)
        os.makedirs(tmp)
        test_run(tmp, cache_gb=0, slots=1000)
        print("-- again, with ple2's own table, 1000 slots per head")
        shutil.rmtree(tmp, ignore_errors=True)
        os.makedirs(tmp)
        test_run(tmp, slots=1000, table="own")
        print("-- again, own table, stopped by a time limit after the first block and run again")
        shutil.rmtree(tmp, ignore_errors=True)
        os.makedirs(tmp)
        test_run(tmp, slots=1000, table="own", cache_gb=0, stop_after=PLE2[2])
        print("-- again, freed rows (the default), stopped by a time limit after the first block and run again")
        shutil.rmtree(tmp, ignore_errors=True)
        os.makedirs(tmp)
        test_run(tmp, cache_gb=0, stop_after=PLE2[2])
        print("-- again, the gate picked by passes on dev jobs (Models, 17 Dec)")
        shutil.rmtree(tmp, ignore_errors=True)
        os.makedirs(tmp)
        test_run(tmp, slots=1000, pick_by="jobs")
        print("-- again, freed rows, stopped inside the first block and run again (run 10, 18 Dec)")
        shutil.rmtree(tmp, ignore_errors=True)
        os.makedirs(tmp)
        test_run(tmp, stop_dumps=10)
        test_dev_guard(tmp)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print(f"{'all passed' if not FAILS else f'{len(FAILS)} failed'}")
    sys.exit(1 if FAILS else 0)
