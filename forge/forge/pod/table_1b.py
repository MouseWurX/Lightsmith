#!/usr/bin/env python3
"""Word-table model 1b: teach freed word-table rows what a low-bit student lost against its higher-bit teacher.

Models' recipe (Bob specs/word-table-train.md, section Model 1b; brain/specs/word-table-1b.json), on Lamplight's
second hash head (ple2, Lamplight 0331, with its own layer list from 0333). Runs on the machine itself, no rented card, no backward pass:

  1. Mask: every vocab token whose text is all Latin (U+0000-024F, U+2000-27BF, U+2190-22FF, or whitespace).
  2. Rows: by default (--table freed, Models 17 Dec) ple2 takes rows of the word table (per_layer_token_embd) that the
     count text never reads (LLAMA_TABLE_COUNT), every one of them with --slots 0. Hiding them costs drift on Qwen 4
     35B but no answers on the 65 held-out jobs (IQ3_XXS, 3 rounds, 17 Dec). With --table own, ple2 reads a small
     table of its own (ple2_table, Lamplight 0334), so nothing is hidden and gate 0 is exactly the student.
  3. The fit file: a copy of the student with the ple2 keys and tensors added (rows map, mask, a projection and a gate
     per PLE layer, gate 0, so it answers like the student with the freed rows dropped) and the freed rows zeroed.
     With --free-bar above 0, dropping them must cost at most that KLD (the worse of held lessons and plain text);
     0 (the recipe's value) logs the cost and never stops.
  4. The layer-local fit, block by block: llama-act-dump (--act-at in, Lamplight 0332) reads the teacher's and the
     student's stream entering each PLE layer (the hyper-connection mean, before its PLE and ple2 add) on the same
     tokens. The gap G_l is teacher less student there; each PLE layer fits the new gap since the PLE layer before it
     (G_l - G_prev), the first PLE layer all of G_l (Models, issue 65). ple2_fit.py fits the rows and projections to it (alternating ridge solves). After each block
     the fitted rows, projections and gates (1) go into the fit file and the student is read again from it, so later
     layers see the earlier fixes.
  5. The gate: one scale from --alphas. With --pick-by jobs (Models, 17 Dec) it is picked by passes on a separate dev
     job set (--dev-jobs, run by --jobs-cmd; ties go to the smaller scale; a dev job that is also a held-out job stops
     the run); otherwise by the lowest KLD to the teacher on one half of the held-back lessons. Drift is logged either
     way. KLD never judges the result; the 65 held-out jobs do.

The output is the student GGUF with the ple2 keys and tensors written into it (gate F32, mask I8, never quantized) and
the fitted values in the freed rows of the word table, at the table's own type. Every other tensor keeps its bytes.

    python3 table_1b.py --student s.gguf --teacher t.gguf --count-text latin.txt --lessons lessons.jsonl
        --work DIR --out out.gguf --report report.json [--bin ENGINE_DIR] [--engine-args "-ngl 99"]
        [--teacher-args "--rpc host:port"] [--heads 2] [--tokens 2000000] [--blocks 4] [--rounds 3] ...

--teacher-args reaches the teacher alone, so the teacher can run over Bob-Net (ggml RPC) on other machines. Prints
`progress` and `step` lines as Lab programs do (docs/lab-recipes.md). Unproven in our lab, as we have yet to test.
"""
import argparse
import gc
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gguf_add  # noqa: E402
from ple2_fit import Ple2Fit  # noqa: E402

ARCH = "qwen4exp"
TABLE = "per_layer_token_embd.weight"
SCALE = "per_layer_tok_embd_s"
ROWS, MASK, OWN = "ple2_rows.weight", "ple2_token_mask.weight", "ple2_table.weight"


def proj_name(il):
    return f"blk.{il}.ple2_proj.weight"


def gate_name(il):
    return f"blk.{il}.ple2_gate.weight"


def say(kind, text):
    print(f"{kind} {text}", flush=True)


# ---------------------------------------------------------------- the Latin mask

def byte_decoder():
    """GPT-2's byte-to-character table, reversed (Qwen's byte-level BPE vocab is written in it)."""
    bs = list(range(ord("!"), ord("~") + 1)) + list(range(ord("\xa1"), ord("\xac") + 1)) + list(range(ord("\xae"), ord("\xff") + 1))
    cs = bs[:]
    n = 0
    for b in range(256):
        if b not in bs:
            bs.append(b)
            cs.append(256 + n)
            n += 1
    return {chr(c): b for b, c in zip(bs, cs)}


def latin_char(ch):
    cp = ord(ch)
    return cp <= 0x024F or 0x2000 <= cp <= 0x27BF or 0x2190 <= cp <= 0x22FF or ch.isspace()


def latin_token(text, dec):
    try:
        raw = bytes(dec[c] for c in text)
    except KeyError:  # not byte-level text (a special token written plainly): judge the characters themselves
        return all(latin_char(c) for c in text)
    try:
        return all(latin_char(c) for c in raw.decode("utf-8"))
    except UnicodeDecodeError:
        # A piece of a character: Latin only if every lead byte starts a 2-byte Latin character (C2-C9) or the
        # E2 range of punctuation, arrows and math (U+2000-2FFF; the cut piece can't say more).
        leads = [b for b in raw if b >= 0xC0]
        return all(0xC2 <= b <= 0xC9 or b == 0xE2 for b in leads)


def latin_mask(tokens, types=None, eos=None):
    dec = byte_decoder()
    m = np.array([1 if latin_token(t, dec) else 0 for t in tokens], np.int8)
    if types is not None:
        m[np.asarray(types) == 3] = 0  # control tokens (EOS, turn marks) never count as Latin text
    if eos is not None and 0 <= eos < len(m):
        m[eos] = 0
    return m


# ---------------------------------------------------------------- the slot formula (Lamplight 0331, set_input)

def multipliers(m, seed):
    rng = np.random.default_rng(seed)
    return [int(x) | 1 for x in rng.integers(1 << 62, (1 << 63) - 1, size=m, dtype=np.int64)]


def windows(ids, mask, mult):
    """For one prompt's token ids: the shared hash (uint64) and whether each token's window is all Latin."""
    ids = np.asarray(ids, np.int64)
    m = len(mult)
    n = len(ids)
    ok_tok = (ids >= 0) & (ids < len(mask))
    lat = np.zeros(n, bool)
    lat[ok_tok] = mask[ids[ok_tok]] != 0
    covered = np.ones(n, bool)
    mixed = np.zeros(n, np.uint64)
    with np.errstate(over="ignore"):
        for j in range(m):
            back = np.full(n, -1, np.int64)
            back[j:] = ids[:n - j] if j else ids
            have = np.zeros(n, bool)
            have[j:] = lat[:n - j] if j else lat
            covered &= have
            term = back.astype(np.uint64) * np.uint64(mult[j])
            mixed = term if j == 0 else mixed ^ term
    return mixed, covered


def slots(ids, mask, mult, head_slots):
    """[T, H] slot numbers (into ple2_rows), -1 where the window isn't all Latin."""
    mixed, covered = windows(ids, mask, mult)
    out = np.full((len(mixed), len(head_slots)), -1, np.int64)
    off = 0
    for h, n in enumerate(head_slots):
        out[covered, h] = (mixed[covered] % np.uint64(n)).astype(np.int64) + off
        off += n
    return out


# ---------------------------------------------------------------- the engine's tools

class Engine:
    """Lamplight's own tools: llama-perplexity (row count, KLD) and llama-act-dump (layer streams)."""

    def __init__(self, bin_dir, engine_args, teacher_args, teacher, ctx):
        self.bin, self.args, self.targs, self.teacher, self.ctx = bin_dir, engine_args, teacher_args, teacher, ctx

    def exe(self, name):
        for n in (name, name + ".exe"):
            p = os.path.join(self.bin, n) if self.bin else shutil.which(n)
            if p and os.path.exists(p):
                return p
        raise SystemExit(f"{name} isn't in {self.bin or 'the path'}; it comes with the Lamplight build.")

    def run(self, tool, model, args, env=None):
        extra = self.args + (self.targs if model == self.teacher else [])
        cmd = [self.exe(tool), "-m", model] + args + extra
        e = dict(os.environ, **(env or {}))
        p = subprocess.run(cmd, env=e, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
        if p.returncode != 0:
            tail = "\n".join(p.stdout.strip().splitlines()[-12:])
            raise SystemExit(f"{tool} stopped (exit {p.returncode}) on {os.path.basename(model)}:\n{tail}")
        return p.stdout

    def count(self, model, text, out):
        self.run("llama-perplexity", model, ["-f", text, "-c", str(self.ctx)], {"LLAMA_TABLE_COUNT": out})
        return np.fromfile(out, dtype="<u4")

    def kld_base(self, model, text, base):
        self.run("llama-perplexity", model, ["-f", text, "-c", str(self.ctx), "--kl-divergence-base", base])

    def kld(self, model, text, base):
        out = self.run("llama-perplexity", model, ["-f", text, "-c", str(self.ctx), "--kl-divergence-base", base, "--kl-divergence"])
        m = re.search(r"Mean\s+KLD:\s+([-+0-9.eE]+)", out)
        if not m:
            raise SystemExit("llama-perplexity printed no mean KLD.")
        return float(m.group(1))

    def dump(self, model, prompts, layers, out, act_max):
        shutil.rmtree(out, ignore_errors=True)
        os.makedirs(out, exist_ok=True)  # llama-act-dump writes into the folder but doesn't make it
        self.run("llama-act-dump", model, ["--act-prompts", prompts, "--act-out", out, "--act-layers", ",".join(map(str, layers)), "--act-max", str(act_max), "--act-dtype", "f16", "--act-tensors", "stream", "--act-at", "in"])
        return read_dump(out, layers)


def read_dump(out, layers):
    """{layer: [T, n_embd] float32}, [prompt ids]. A dump wider than the model (the hyper-connection streams side by
    side) is averaged over its streams: ple2 adds the same vector to every stream, so it moves their mean by that."""
    info = json.load(open(os.path.join(out, "info.json")))
    ids = [json.loads(x)["ids"] for x in open(os.path.join(out, "index.jsonl")) if x.strip()]
    n = sum(len(i) for i in ids)
    dt = np.float16 if info.get("dtype", "f16") == "f16" else np.float32
    streams = {}
    for l in layers:
        f = os.path.join(out, f"layer-{l}.{info.get('dtype', 'f16')}")
        a = np.fromfile(f, dtype=dt)
        if n == 0 or a.size % n:
            raise SystemExit(f"{f} holds {a.size} values for {n} tokens. The engine may not name this model's layer stream yet (Lamplight, act-dump stream mode).")
        streams[l] = a.reshape(n, -1).astype(np.float32)
    return streams, ids


# ---------------------------------------------------------------- the GGUF

def facts(path):
    import gguf

    r = gguf.GGUFReader(path)
    try:
        return _facts(r, path)
    finally:
        del r
        gc.collect()  # the reader maps the whole file; on Windows that counts in the working set until it is freed


def _facts(r, path):
    def val(k, d=None):
        f = r.fields.get(k)
        return f.contents() if f is not None else d

    t = next((x for x in r.tensors if x.name == TABLE), None)
    if t is None:
        raise SystemExit(f"{os.path.basename(path)} has no word table ({TABLE}); is it a Qwen 4 file?")
    width, n_rows = int(t.shape[0]), int(t.shape[1])
    layers = val(f"{ARCH}.ple.layers")
    if layers is None:  # no list: the layers that carry PLE tensors of their own
        layers = sorted({int(x.name.split(".")[1]) for x in r.tensors if x.name.startswith("blk.") and ".ple" in x.name and "ple2" not in x.name})
    return {
        "arch": val("general.architecture"), "n_embd": int(val(f"{ARCH}.embedding_length", 0)), "n_layer": int(val(f"{ARCH}.block_count", 0)),
        "ple_layers": [int(x) for x in layers], "mtp_layers": sorted({int(x.name.split(".")[1]) for x in r.tensors if x.name.startswith("blk.") and "nextn" in x.name}), "width": width, "rows": n_rows, "type": t.tensor_type, "row_bytes": int(t.n_bytes) // n_rows,
        "offset": int(t.data_offset), "tokens": [str(x) for x in (val("tokenizer.ggml.tokens") or [])],
        "types": val("tokenizer.ggml.token_type"), "eos": val("tokenizer.ggml.eos_token_id"),
        "has_ple2": f"{ARCH}.ple2.n_heads" in r.fields, "scale": next((np.array(x.data, np.float32).reshape(-1) for x in r.tensors if x.name.startswith(SCALE)), None),
    }


def ple2_layers(a, s):
    """The layers ple2 adds at (Lamplight 0333, key qwen4exp.ple2.layers, 0-based). --ple2-layers "auto" (Models,
    issue 65): every layer from 1 up, but the MTP block; a list like 1-39 or 1,2,5 names them; "ple" keeps PLE's own."""
    v = str(getattr(a, "ple2_layers", "auto") or "auto").strip()
    if v == "ple":
        return list(s["ple_layers"])
    if v == "auto":
        return [l for l in range(1, s["n_layer"]) if l not in s["mtp_layers"]]
    out = []
    for part in v.split(","):
        lo, _, hi = part.strip().partition("-")
        out += list(range(int(lo), int(hi or lo) + 1))
    bad = [l for l in out if l in s["mtp_layers"] or not 0 <= l < s["n_layer"]]
    if bad:
        raise SystemExit(f"ple2 can't add at layer {bad[0]} (the MTP block, or past the last layer).")
    return sorted(set(out))


def table_facts(path, name):
    """Where a 2-D table tensor's rows are in a file, as write_rows needs them."""
    import gguf

    r = gguf.GGUFReader(path)
    t = next(x for x in r.tensors if x.name == name)
    rows = int(t.shape[1])
    out = {"offset": int(t.data_offset), "row_bytes": int(t.n_bytes) // rows, "type": t.tensor_type, "width": int(t.shape[0]), "rows": rows, "scale": None}
    del r, t
    gc.collect()
    return out


def zero_table(rows, width, ty):
    """An all-zero table as the bytes gguf_add writes: a float array, or for a quantized type its raw bytes (zero
    bytes are zero values in the q4/q5/q8 block types)."""
    import gguf

    qt = gguf.GGMLQuantizationType[ty]
    if ty in gguf_add.NP_OF:
        return np.zeros((rows, width), gguf_add.NP_OF[ty]), ty
    blk, size = gguf.GGML_QUANT_SIZES[qt]
    return np.zeros((rows, width // blk * size), np.uint8), ty


def row_codec(f, ggml_lib):
    """Encodes float rows to the table's own type (as gguf_swap does: gguf-py, else the engine's ggml)."""
    import gguf_swap

    ggml = gguf_swap.Ggml(ggml_lib) if ggml_lib else None
    scale = f["scale"]

    def enc(rows):
        rows = np.asarray(rows, np.float32)
        if scale is not None and scale.size in (1, rows.shape[1]):
            s = np.where(scale == 0, 1.0, scale)
            rows = rows / s.reshape(1, -1)
        return gguf_swap.encode(rows, gguf_swap_type(f["type"]), f["row_bytes"], ggml)

    return enc


def gguf_swap_type(t):
    import gguf

    return gguf.GGMLQuantizationType(int(t))


def runs(rows, most=65536):
    """Sorted row ids as (start, length) runs of neighbours, found with numpy (a table has 160M rows)."""
    rows = np.asarray(rows, np.int64)
    if not len(rows):
        return []
    cut = np.nonzero(np.diff(rows) != 1)[0] + 1
    starts = np.concatenate([[0], cut])
    ends = np.concatenate([cut, [len(rows)]])
    out = []
    for i, j in zip(starts.tolist(), ends.tolist()):
        for k in range(i, j, most):
            out.append((k, min(j, k + most)))
    return out


def write_rows(path, f, table_rows, values, enc):
    """Writes rows of the word table in place, in runs of neighbouring rows."""
    order = np.argsort(table_rows)
    rows, vals = np.asarray(table_rows)[order], np.asarray(values)[order]
    off, rb = f["offset"], f["row_bytes"]
    with open(path, "r+b") as fh:
        for i, j in runs(rows):
            fh.seek(off + int(rows[i]) * rb)
            fh.write(enc(vals[i:j]))


def zero_rows(path, f, table_rows, enc):
    z = enc(np.zeros((1, f["width"]), np.float32))
    rows = np.sort(np.asarray(table_rows, np.int64))
    off, rb = f["offset"], f["row_bytes"]
    with open(path, "r+b") as fh:
        for i, j in runs(rows):
            fh.seek(off + int(rows[i]) * rb)
            fh.write(z * (j - i))


# ---------------------------------------------------------------- text

def lesson_text(line):
    v = json.loads(line)
    if isinstance(v.get("messages"), list):
        parts = []
        for m in v["messages"]:
            c = m.get("content")
            if isinstance(c, list):
                c = "\n".join(str(x.get("text", "")) for x in c if isinstance(x, dict))
            if c:
                parts.append(str(c))
        return "\n".join(parts)
    return "\n".join(str(v[k]) for k in ("prompt", "text", "a", "answer") if v.get(k))


def prompts_from(lessons, tokens, held, act_max):
    """Lesson texts, cut to about --act-max tokens, until about `tokens` tokens; every 1/held-th (by hash) held back."""
    train, back, n = [], [], 0
    for line in open(lessons, encoding="utf-8"):
        if not line.strip():
            continue
        t = lesson_text(line).strip()
        if not t:
            continue
        t = t[:act_max * 4]
        h = int(hashlib.sha256(t.encode()).hexdigest()[:8], 16) / 0xFFFFFFFF
        (back if h < held else train).append(t)
        n += min(act_max, len(t) // 4 + 1)
        if n >= tokens:
            break
    return train, back


def escape(t):
    return t.replace("\\", "\\\\").replace("\r", "").replace("\n", "\\n")


def write_chunks(train, work, chunk_tokens, act_max):
    """Prompt files of about chunk_tokens tokens each, for llama-act-dump."""
    per = max(1, chunk_tokens // act_max)
    files = []
    for k in range(0, len(train), per):
        p = os.path.join(work, f"prompts-{len(files):03d}.txt")
        with open(p, "w", encoding="utf-8") as fh:
            for t in train[k:k + per]:
                fh.write(escape(t) + "\n")
        files.append(p)
    return files


# ---------------------------------------------------------------- the run

def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--student", required=True)
    ap.add_argument("--teacher", required=True)
    ap.add_argument("--count-text", required=True, help="Latin, code and math text, at least 200 MB, for the row count")
    ap.add_argument("--lessons", required=True, help="lesson set (jsonl): the training text both files read")
    ap.add_argument("--tokens", type=int, default=2_000_000)
    ap.add_argument("--blocks", type=int, default=4)
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--row-ridge", type=float, default=1e-2)
    ap.add_argument("--proj-ridge", type=float, default=1e-3)
    ap.add_argument("--alphas", default="0,0.25,0.5,0.75,1")
    ap.add_argument("--free-bar", type=float, default=0.02)
    ap.add_argument("--work", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--report", required=True)
    ap.add_argument("--counts", default="", help="row counts already made (LLAMA_TABLE_COUNT .u32 files, comma-separated, summed), e.g. from slices of the count text counted in separate jobs; the count step is then skipped")
    ap.add_argument("--ple2-layers", default="auto", help='layers ple2 adds at: "auto" (1 up, but MTP), "ple" (PLE\'s own), or a list like 1-39')
    ap.add_argument("--table", choices=["own", "freed"], default="freed", help="freed (the default, Models 17 Dec): rows of the word table that the count text never reads; own: ple2 reads its own table (Lamplight 0334)")
    ap.add_argument("--table-type", default="Q8_0", help="type of ple2's own table (Q8_0, F16, F32...)")
    ap.add_argument("--plain-bytes", type=int, default=100_000, help="plain text for the drift check, from the count text's end. A KLD base holds every token's full odds (about 250 KB a token on Qwen 4), so 100 KB of text makes about 6 GB")
    ap.add_argument("--heads", type=int, default=2, help="ple2 hash heads")
    ap.add_argument("--ngram", type=int, default=3)
    ap.add_argument("--slots", type=int, default=0, help="slots per head. freed: each slot a freed row the engine hides from the first table (0, the default: every freed row; hiding all 86M unread rows on Qwen 4 35B cost 0.18 KLD but no held-out answers). own: rows of ple2's own table (0: 1M)")
    ap.add_argument("--chunk", type=int, default=65536, help="tokens per activation-dump chunk")
    ap.add_argument("--act-max", type=int, default=512)
    ap.add_argument("--held", type=float, default=0.1)
    ap.add_argument("--ctx", type=int, default=512)
    ap.add_argument("--cache-gb", type=float, default=64, help="keep a block's targets on disk up to this size, else read again each pass")
    ap.add_argument("--bin", default=os.environ.get("LAB_ENGINE_BIN", ""), help="folder with llama-perplexity and llama-act-dump")
    ap.add_argument("--engine-args", default="")
    ap.add_argument("--teacher-args", default="", help="for the teacher alone, e.g. --rpc host:port (Bob-Net)")
    ap.add_argument("--ggml-lib", default="", help="the engine's libggml-base, for table types gguf-py can't write")
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--pick-by", choices=["kld", "jobs"], default="kld", help="how the gate scale is picked: jobs (Models, 17 Dec: passes on the dev jobs, ties to the smaller scale) or kld (drift to the teacher on one half of the held-back lessons)")
    ap.add_argument("--dev-jobs", default="", help="the dev (tuning) jobs, jsonl: same writers as the held-out jobs, new seeds. Never the held-out jobs")
    ap.add_argument("--held-out-jobs", default=os.environ.get("LAB_HELD_OUT_JOBS", ""), help="the held-out jobs file; with it, a dev job that is also a held-out job stops the run")
    ap.add_argument("--jobs-cmd", default=os.environ.get("LAB_JOBS_CMD", ""), help="command that runs jobs on a model and writes the result: {model}, {jobs} and {out} are filled in. The result is JSON with \"passed\" (a number) or \"jobs\" (a list of objects with \"pass\")")
    a = ap.parse_args(argv)
    eng = Engine(a.bin, shlex.split(a.engine_args), shlex.split(a.teacher_args), a.teacher, a.ctx)
    return run(a, eng)


def job_lines(path):
    """The jobs of a jsonl file as (hash, line): the hash is of the job's JSON with sorted keys, so spacing doesn't count."""
    out = []
    for ln in open(path, encoding="utf-8"):
        ln = ln.strip()
        if ln:
            out.append(hashlib.sha256(json.dumps(json.loads(ln), sort_keys=True).encode()).hexdigest())
    return out


def check_dev_jobs(a):
    """Models (17 Dec, test method 5): the dev jobs pick between choices, the 65 held-out jobs only give verdicts."""
    if not a.dev_jobs or not os.path.exists(a.dev_jobs):
        raise SystemExit("Picking the gate by jobs needs the dev jobs file (--dev-jobs).")
    if any(x in os.path.basename(a.dev_jobs).lower() for x in ("held-out", "heldout", "held_out")):
        raise SystemExit("The dev jobs file looks like the held-out jobs. Held-out jobs only give the verdict; use the dev set.")
    if not a.jobs_cmd:
        raise SystemExit("Picking the gate by jobs needs a command that runs them (--jobs-cmd or LAB_JOBS_CMD).")
    dev = job_lines(a.dev_jobs)
    if not dev:
        raise SystemExit("The dev jobs file has no jobs.")
    if a.held_out_jobs:
        same = set(dev) & set(job_lines(a.held_out_jobs))
        if same:
            raise SystemExit(f"{len(same)} dev jobs are also held-out jobs. Make the dev set with new seeds.")
    return len(dev)


def job_passes(a, model, out):
    """Runs the dev jobs on a model with --jobs-cmd and reads how many passed."""
    q = (lambda x: '"' + x + '"') if os.name == "nt" else shlex.quote  # cmd.exe on Windows, sh elsewhere
    cmd = a.jobs_cmd.format(model=q(os.path.abspath(model)), jobs=q(os.path.abspath(a.dev_jobs)), out=q(os.path.abspath(out)))
    r = subprocess.run(cmd, shell=True)
    if r.returncode != 0 or not os.path.exists(out):
        raise SystemExit(f"The jobs command failed (exit {r.returncode}) or wrote no result for {os.path.basename(model)}.")
    res = json.load(open(out, encoding="utf-8"))
    if isinstance(res, dict) and "passed" in res:
        return int(res["passed"]), int(res.get("run", 0))
    jobs = res.get("jobs", []) if isinstance(res, dict) else res
    return sum(1 for j in jobs if j.get("pass")), len(jobs)


def run(a, eng):
    os.makedirs(a.work, exist_ok=True)
    if getattr(a, "pick_by", "kld") == "jobs":
        check_dev_jobs(a)
    rep = {"method": "layer-local fit (Models, word-table-1b)", "settings": {k: v for k, v in vars(a).items() if k not in ("bin",)}}
    alphas = [float(x) for x in a.alphas.split(",") if x.strip()]

    def done(rep):
        json.dump(rep, open(a.report, "w"), indent=1, default=lambda o: o.item() if hasattr(o, "item") else str(o))
        return rep

    # 1. the files and the mask
    say("step", "Reading the student and the teacher")
    s, t = facts(a.student), facts(a.teacher)
    if s["has_ple2"]:
        raise SystemExit("The student already has ple2 keys; start from a file without them.")
    if (s["rows"], s["width"], len(s["tokens"])) != (t["rows"], t["width"], len(t["tokens"])):
        raise SystemExit("The student and the teacher have different word tables or vocabularies; they must be the same model at two bit widths.")
    ple = ple2_layers(a, s)
    if not ple:
        raise SystemExit("No layers to add ple2 at.")
    mask = latin_mask(s["tokens"], s["types"], s["eos"])
    rep["model"] = {"rows": s["rows"], "width": s["width"], "embd": s["n_embd"], "pleLayers": s["ple_layers"], "ple2Layers": ple, "vocab": len(mask), "latinTokens": int(mask.sum())}
    say("progress", "0.02")

    H = a.heads
    mult = multipliers(a.ngram, a.seed)
    own = getattr(a, "table", "own") == "own"
    mb = os.path.getsize(a.count_text) / 1e6
    if own:
        # 2. ple2's own table (Models, spec section 1c; Lamplight 0334): nothing of the word table is hidden, so gate 0
        # is exactly the student and there is no free bar.
        per = a.slots or 1_000_000
        head_slots = [per] * H
        rows_map = None
        rep["table"] = {"mode": "own", "slotsPerHead": per, "heads": H, "type": a.table_type}
        return run_rest(a, eng, rep, done, alphas, s, ple, mask, mult, head_slots, rows_map, None, mb)
    # 2. freed rows
    say("step", "Counting the word-table rows the count text reads")
    given = [x for x in getattr(a, "counts", "").split(",") if x.strip()]
    if given:
        counts = np.zeros(s["rows"], np.uint64)
        for g in given:
            c = np.fromfile(g.strip(), dtype="<u4")
            if c.size != s["rows"]:
                raise SystemExit(f"{g} has {c.size} rows; the table has {s['rows']}.")
            counts += c
    else:
        counts = eng.count(a.student, a.count_text, os.path.join(a.work, "rows.u32"))
    if counts.size != s["rows"]:
        raise SystemExit(f"The row count has {counts.size} rows; the table has {s['rows']}. The engine may predate LLAMA_TABLE_COUNT (Lamplight 0305).")
    freed = np.nonzero(counts == 0)[0].astype(np.int64)
    per = min(a.slots, len(freed) // H) if a.slots else len(freed) // H
    if per <= 0 or per * H > len(freed):
        raise SystemExit(f"{len(freed)} rows are free; {H} heads of {per} slots need more.")
    rng = np.random.default_rng(a.seed)
    pick = np.sort(rng.choice(freed, per * H, replace=False)) if per * H < len(freed) else freed
    rows_map = np.concatenate([pick[h::H][:per] for h in range(H)]).astype(np.int32)
    head_slots = [per] * H
    rep["freed"] = {"countTextMB": round(mb, 1), "free": int(len(freed)), "share": round(len(freed) / s["rows"], 4), "slotsPerHead": per, "heads": H}
    say("progress", "0.15")
    return run_rest(a, eng, rep, done, alphas, s, ple, mask, mult, head_slots, rows_map, freed, mb)


def run_rest(a, eng, rep, done, alphas, s, ple, mask, mult, head_slots, rows_map, freed, mb):
    H, per = len(head_slots), head_slots[0]
    own = rows_map is None
    import gguf

    T = gguf.GGUFValueType
    fit = os.path.join(a.work, "student-ple2.gguf")
    # A run can stop at a job's time limit and go on in the next job with the same arguments: the fit file and
    # <work>/state.json + state.npz carry what is done (the stock drift, each fitted block).
    state_json, state_npz = os.path.join(a.work, "state.json"), os.path.join(a.work, "state.npz")
    key = hashlib.sha256(json.dumps([os.path.abspath(a.student), os.path.abspath(a.teacher), os.path.abspath(a.lessons), a.tokens, a.blocks, a.rounds, a.row_ridge, a.proj_ridge, per, H, own, getattr(a, "table_type", ""), a.ngram, a.seed, ple, a.held, a.act_max, a.chunk]).encode()).hexdigest()[:16]
    st = None
    if os.path.exists(state_json) and os.path.exists(fit):
        st = json.load(open(state_json))
        if st.get("key") != key:
            st = None
    if st is None:
        for x in (state_json, state_npz):
            if os.path.exists(x):
                os.remove(x)

    def save_state(**kw):
        nonlocal st
        st = dict(st or {"key": key}, **kw)
        json.dump(st, open(state_json, "w"), default=lambda o: o.item() if hasattr(o, "item") else str(o))

    # 3. the fit file
    k2 = H * s["width"]
    keys = {
        f"{ARCH}.ple2.n_heads": (H, T.UINT32), f"{ARCH}.ple2.ngram_size": (a.ngram, T.UINT32),
        f"{ARCH}.ple2.layer_multipliers": (mult, T.ARRAY, T.UINT64), f"{ARCH}.ple2.head_slots": (head_slots, T.ARRAY, T.UINT64),
    }
    tens = {MASK: (mask, "I8")}
    if own:
        tens[OWN] = zero_table(per * H, s["width"], a.table_type)
    else:
        tens[ROWS] = (rows_map, "I32")
    keys[f"{ARCH}.ple2.layers"] = (ple, T.ARRAY, T.UINT32)
    for il in ple:
        tens[proj_name(il)] = (np.zeros((s["n_embd"], k2), np.float32), "F32")
        tens[gate_name(il)] = (np.zeros(s["n_embd"], np.float32), "F32")
    if st is None:
        say("step", "Writing the ple2 tensors into a copy of the student")
        same, differ = gguf_add.add(a.student, fit, keys, tens)
        if differ:
            raise SystemExit(f"{len(differ)} tensors changed while copying the student: {', '.join(differ[:3])}.")
    else:
        say("step", f"Going on from the last job: {len(st.get('blocks', []))} blocks fitted")
    f = table_facts(fit, OWN) if own else facts(fit)
    enc = row_codec(f, a.ggml_lib)
    if not own and st is None:
        zero_rows(fit, f, rows_map, enc)
    if st is None:
        save_state(stage="file")
    say("progress", "0.23")

    # 4. the texts and the free bar
    train, back = prompts_from(a.lessons, a.tokens, a.held, a.act_max)
    if not train or not back:
        raise SystemExit("The lesson set is too small to hold text back for judging.")
    if len(back) < 2:
        raise SystemExit("The lesson set is too small to hold back two halves (one picks the gate, the other judges).")
    # Models (issue 65): the gate is picked on one half of the held-back text and judged on the other.
    tune, held = os.path.join(a.work, "held-tune.txt"), os.path.join(a.work, "held.txt")
    open(tune, "w", encoding="utf-8").write("\n\n".join(back[0::2]))
    open(held, "w", encoding="utf-8").write("\n\n".join(back[1::2]))
    plain = os.path.join(a.work, "plain.txt")
    with open(a.count_text, "rb") as fh:
        fh.seek(max(0, os.path.getsize(a.count_text) - a.plain_bytes))
        open(plain, "wb").write(fh.read())
    sb, tb, tpb, spb, ttb = (os.path.join(a.work, x) for x in ("student-held.kld", "teacher-held.kld", "teacher-plain.kld", "student-plain.kld", "teacher-tune.kld"))
    have_stock = st is not None and "stock" in st and all(os.path.exists(x) for x in (tb, ttb, tpb))
    if have_stock:
        rep["stock"] = st["stock"]
        if "freed" in st:
            rep["freed"] = st["freed"]
    if not own and not have_stock:
        # Models: measure the free bar on held lessons and plain text, and gate on the worse.
        say("step", "Measuring what hiding the freed rows costs")
        eng.kld_base(a.student, held, sb)
        eng.kld_base(a.student, plain, spb)
        costs = {"held": eng.kld(fit, held, sb), "plain": eng.kld(fit, plain, spb)}
        cost = max(costs.values())
        rep["freed"].update({"cost": cost, "costs": costs})
    if not own and not have_stock and a.free_bar > 0 and cost > a.free_bar:  # --free-bar 0: logged only, never stops (Models)
        rep["summary"] = [f"Hiding {len(rows_map):,} of the {len(freed):,} free rows costs {cost:.4f} KLD, over the bar of {a.free_bar}. Use fewer slots (--slots) or more count text."]
        done(rep)
        raise SystemExit(rep["summary"][0])
    if not have_stock:
        say("step", "Reading the teacher's odds on held-back text")
        eng.kld_base(a.teacher, held, tb)
        eng.kld_base(a.teacher, tune, ttb)
        eng.kld_base(a.teacher, plain, tpb)
        say("step", "Measuring the student's drift to the teacher")
        rep["stock"] = {"heldKld": eng.kld(a.student, held, tb), "plainKld": eng.kld(a.student, plain, tpb)}
        save_state(stock=rep["stock"], **({"freed": rep["freed"]} if "freed" in rep else {}))
    stock_held, stock_plain = rep["stock"]["heldKld"], rep["stock"]["plainKld"]
    say("progress", "0.33")

    # 5. the fit, block by block
    chunks = write_chunks(train, a.work, a.chunk, a.act_max)
    nb = max(1, min(a.blocks, len(ple)))
    blocks = [[int(v) for v in x] for x in np.array_split(np.array(ple), nb)]
    fitter = Ple2Fit(s["width"], H, ple, s["n_embd"], a.row_ridge, a.proj_ridge, a.seed)
    slot_id = np.full(per * H, -1, np.int64)
    rep["blocks"] = list(st.get("blocks", [])) if st else []
    if rep["blocks"] and os.path.exists(state_npz):
        with np.load(state_npz) as z:  # closed at once: Windows can't replace or remove an open file
            slot_id, fitter.rows, fitter.head = np.array(z["slot_id"]), np.array(z["rows"]), np.array(z["head"])
            for l in ple:
                if f"p{l}" in z:
                    fitter.proj[l] = np.array(z[f"p{l}"])
    else:
        rep["blocks"] = []
    est_gb = a.tokens * (1 - a.held) * (len(ple) / nb) * s["n_embd"] * 2 / 1e9
    cached = est_gb <= a.cache_gb
    for bi, blk in enumerate(blocks):
        if bi < len(rep["blocks"]):
            continue  # fitted in an earlier job
        # Models (issue 65): the gap G_il = teacher less student at layer il's input (before its PLE and ple2 add), on
        # the same tokens; each PLE layer fits the new gap since the PLE layer before it, the first PLE layer all of it.
        prev = {l: (ple[ple.index(l) - 1] if ple.index(l) else None) for l in blk}
        need = sorted(set(blk) | {p for p in prev.values() if p is not None})
        cache_dir = os.path.join(a.work, f"block-{bi}")
        os.makedirs(cache_dir, exist_ok=True)

        def targets(k):
            p = chunks[k]
            ts, ids = eng.dump(a.teacher, p, need, os.path.join(a.work, "dump-t"), a.act_max)
            ss, ids2 = eng.dump(fit, p, need, os.path.join(a.work, "dump-s"), a.act_max)
            if ids != ids2:
                raise SystemExit("The student and the teacher read the training text as different tokens.")
            shutil.rmtree(os.path.join(a.work, "dump-t"), ignore_errors=True)
            shutil.rmtree(os.path.join(a.work, "dump-s"), ignore_errors=True)
            D = s["n_embd"]

            def mean(x):
                return x.reshape(x.shape[0], -1, D).mean(1) if x.shape[1] != D else x

            ts = {l: mean(v) for l, v in ts.items()}
            ss = {l: mean(v) for l, v in ss.items()}
            sl = np.concatenate([slots(i, mask, mult, head_slots) for i in ids])
            out = {}
            for l in blk:
                r = ts[l] - ss[l]
                if prev[l] is not None:
                    r = r - (ts[prev[l]] - ss[prev[l]])
                out[l] = r
            return out, sl

        def to_rows(sl):
            """Slots (global ids) to the fitter's rows, growing it for slots not seen yet. The cache keeps slots, not
            rows, so a later job (whose fitter starts over for this block) can read it (run 10, 18 Dec)."""
            new = np.unique(sl[sl >= 0])
            new = new[slot_id[new] < 0]
            if len(new):
                slot_id[new] = fitter.grow(np.searchsorted(np.cumsum(head_slots), new, side="right"))
            return np.where(sl >= 0, slot_id[np.maximum(sl, 0)], -1)

        def gen():
            for k in range(len(chunks)):
                f_ = os.path.join(cache_dir, f"c{k:03d}.npz")
                sl = None
                if cached and os.path.exists(f_):
                    with np.load(f_) as z:
                        if "slots" in z:  # an older program's cache (rows, not slots) is read again
                            sl = np.array(z["slots"])
                            out = {l: z[f"r{l}"].astype(np.float32) for l in blk}
                if sl is None:
                    out, sl = targets(k)
                    if cached:  # written whole, then renamed, so a job stopped mid-write leaves no half file
                        tmp_ = f_ + ".part.npz"
                        np.savez(tmp_, slots=sl, **{f"r{l}": v.astype(np.float16) for l, v in out.items()})
                        os.replace(tmp_, f_)
                rows = to_rows(sl)
                for l in blk:
                    yield l, out[l], rows

        def said(k, used, left, base, bi=bi):
            say("step", f"Block {bi + 1} of {nb}, round {k} of {a.rounds}: {used:,} rows" + (f", {left / max(base, 1e-12):.1%} of the gap left" if left is not None else ""))
            say("progress", f"{0.33 + 0.5 * (bi + k / a.rounds) / nb:.3f}")

        # Rows feed every PLE layer, so a later block's solve is pulled toward the rows the earlier blocks fitted.
        fitter.prior = fitter.rows.copy() if bi else None
        hist = fitter.fit(gen, a.rounds, said, measure=cached)
        # into the fit file, gates at 1, so the next block reads the student with these fixes
        touched = np.nonzero(slot_id >= 0)[0]
        write_rows(fit, f, touched if own else rows_map[touched], fitter.rows[slot_id[touched]], enc)
        for l in blk:
            gguf_add.set_tensor(fit, proj_name(l), fitter.proj[l], "F32")
            gguf_add.set_tensor(fit, gate_name(l), np.ones(s["n_embd"], np.float32), "F32")
        shutil.rmtree(cache_dir, ignore_errors=True)
        rep["blocks"].append({"layers": blk, "rounds": hist, "cached": cached})
        fitted = [l for b in rep["blocks"] for l in b["layers"]]
        np.savez(state_npz, slot_id=slot_id, rows=fitter.rows, head=fitter.head, **{f"p{l}": fitter.proj[l] for l in fitted})
        save_state(blocks=rep["blocks"])

    # 6. the gate: by passes on the dev jobs (Models, 17 Dec; ties go to the smaller scale), or by drift. KLD is logged.
    by_jobs = getattr(a, "pick_by", "kld") == "jobs"
    say("step", "Choosing the gate by passes on the dev jobs" if by_jobs else "Choosing the gate by drift to the teacher")
    sweep = []
    dev_key = os.path.abspath(a.dev_jobs) if by_jobs else ""
    picked = dict((st or {}).get("pick", {})) if (st or {}).get("pickJobs") == dev_key else {}
    for i, al in enumerate(alphas):
        for l in ple:
            gguf_add.set_tensor(fit, gate_name(l), np.full(s["n_embd"], al, np.float32), "F32")
        x = {"alpha": al, "tuneKld": eng.kld(fit, tune, ttb)}
        if by_jobs:
            if str(al) not in picked:  # a dev run takes a while; one saved per scale, so the next job goes on
                say("step", f"Running the dev jobs at gate {al}")
                picked[str(al)] = job_passes(a, fit, os.path.join(a.work, f"dev-{al}.json"))
                save_state(pick=picked, pickJobs=dev_key)
            x["passed"], x["run"] = picked[str(al)]
        sweep.append(x)
        say("progress", f"{0.83 + 0.14 * (i + 1) / len(alphas):.3f}")
    if by_jobs:
        best = min(sweep, key=lambda x: (-x["passed"], x["alpha"]))
    else:
        best = min(sweep, key=lambda x: x["tuneKld"])
    for l in ple:
        gguf_add.set_tensor(fit, gate_name(l), np.full(s["n_embd"], best["alpha"], np.float32), "F32")
    held_kld, plain_kld = eng.kld(fit, held, tb), eng.kld(fit, plain, tpb)
    os.makedirs(os.path.dirname(os.path.abspath(a.out)), exist_ok=True)
    shutil.move(fit, a.out)
    for x in (state_json, state_npz):
        if os.path.exists(x):
            os.remove(x)

    # KLD is logged, never a verdict (Squeak, 16 Dec): only the 65 held-out jobs judge a result (the card's compare).
    rep.update({"alpha": best["alpha"], "sweep": sweep, "fitted": {"heldKld": held_kld, "plainKld": plain_kld}, "file": a.out, "rowsTaught": int((slot_id >= 0).sum())})
    rep["summary"] = [
        f"{rep['rowsTaught']:,} {'table rows' if own else 'freed rows'} taught over {len(ple)} layers; gate {best['alpha']}, " + (f"picked by dev-job passes ({best['passed']} of {best['run']})." if by_jobs else "picked on one half of the held-back lessons."),
        f"Drift to the teacher, logged: judging half {stock_held:.4f} stock, {held_kld:.4f} taught; plain text {stock_plain:.4f} stock, {plain_kld:.4f} taught.",
        "Judge it with the 65 held-out jobs (stock against taught, on the card) and a writing-speed check.",
    ]
    if by_jobs:
        rep["table"] = {"head": ["Gate", "Dev jobs passed", "Drift to teacher (logged)"], "rows": [[x["alpha"], f"{x['passed']} of {x['run']}", round(x["tuneKld"], 5)] for x in sweep]}
    else:
        rep["table"] = {"head": ["Gate", "Drift to teacher, picking half (logged)"], "rows": [[x["alpha"], round(x["tuneKld"], 5)] for x in sweep]}
    say("progress", "1")
    return done(rep)


if __name__ == "__main__":
    main()
