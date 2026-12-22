#!/usr/bin/env python3
"""CPU self-test for word-table training: the trace import, the sparse table training on a tiny model, and writing
one tensor into a GGUF. Needs torch, numpy and gguf (pip install gguf); no card, no download.

    python3 selftest_table.py
"""
import json
import os
import shutil
import struct
import sys
import tempfile
import types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import numpy as np
import torch

import gguf_swap
import table_lessons
import table_train

FAILS = []


def check(ok, what):
    print(("ok   " if ok else "FAIL ") + what)
    if not ok:
        FAILS.append(what)


# ---------------------------------------------------------------- a tiny chat model with a hashed word-pair table


class Tok:
    """Characters as ids; the chat layout data.render reads: <|im_start|> role \\n content <|im_end|>."""

    SPECIAL = {"<|im_start|>": 1, "<|im_end|>": 2, "assistant": 3, "user": 4, "system": 5, "tool": 6, "\n": 7}

    def get_vocab(self):
        return dict(self.SPECIAL)

    def convert_tokens_to_ids(self, t):
        return self.SPECIAL[t]

    def encode(self, text, add_special_tokens=False):
        if text in self.SPECIAL:
            return [self.SPECIAL[text]]
        return [8 + (ord(c) % 56) for c in text]

    def apply_chat_template(self, msgs, tools=None, tokenize=True, add_generation_prompt=False):
        ids = []
        for m in msgs:
            body = m.get("content") or ""
            for c in m.get("tool_calls") or []:
                body += json.dumps({"name": c["function"]["name"], "arguments": c["function"]["arguments"]})
            ids += [1, self.SPECIAL[m["role"]], 7] + self.encode(body) + [2]
        return ids


class Tiny(torch.nn.Module):
    ROWS, COLS = 1000, 32

    def __init__(self):
        super().__init__()
        g = torch.Generator().manual_seed(0)
        self.embed = torch.nn.Embedding(64, 16)
        self.per_layer_table = torch.nn.Embedding(self.ROWS, self.COLS)
        self.proj = torch.nn.Linear(self.COLS, 16, bias=False)
        self.mix = torch.nn.Linear(16, 16)
        self.head = torch.nn.Linear(16, 64, bias=False)
        for p in self.parameters():
            p.data = torch.randn(p.shape, generator=g) * 0.3
        self.config = types.SimpleNamespace(model_type="tiny")

    def forward(self, input_ids, logits_to_keep=None):
        x = input_ids
        prev = torch.cat([torch.zeros_like(x[:, :1]), x[:, :-1]], dim=1)
        rows = (prev * 31 + x * 7) % self.ROWS
        h = self.embed(x) + self.proj(self.per_layer_table(rows))
        h = torch.tanh(self.mix(h))
        if logits_to_keep is not None and torch.is_tensor(logits_to_keep):
            h = h[:, logits_to_keep]
        return types.SimpleNamespace(logits=self.head(h))


def lesson(i, words):
    return {"idea": f"t{i}", "messages": [
        {"role": "user", "content": f"fix bug {i}"},
        {"role": "assistant", "content": "", "set": "coding", "tool_calls": [{"function": {"name": "run_command", "arguments": json.dumps({"cmd": "bash", "args": ["-c", "pytest"], "cwd": "/t"})}}]},
        {"role": "tool", "content": "3 passed"},
        {"role": "assistant", "content": words, "set": "coding"}]}


def test_training(tmp):
    with open(os.path.join(tmp, "lessons.jsonl"), "w") as f:
        for i in range(30):
            f.write(json.dumps(lesson(i, "fixed the bug and the tests pass")) + "\n")
    with open(os.path.join(tmp, "val.jsonl"), "w") as f:
        for i in range(30, 34):
            f.write(json.dumps(lesson(i, "fixed the bug and the tests pass")) + "\n")
    json.dump({"coding": {"system": "s", "tools": []}}, open(os.path.join(tmp, "toolsets.json"), "w"))
    open(os.path.join(tmp, "plain.txt"), "w").write("plain words about the weather and rivers. " * 400)
    model = Tiny()
    stock = model.per_layer_table.weight.detach().clone()
    frozen = {n: p.detach().clone() for n, p in model.named_parameters() if "per_layer" not in n}
    tok = Tok()
    ids, mask = table_train.lesson_samples(tok, os.path.join(tmp, "lessons.jsonl"), 4096)[0]
    before = float(table_train.lesson_loss(model, ids, mask, "cpu")[0])
    args = types.SimpleNamespace(lessons=os.path.join(tmp, "lessons.jsonl"), val="", work=tmp, anchor_share=0.15, anchor=os.path.join(tmp, "plain.txt"),
                                 anchor_lessons="", lr=0.05, pull=1e-4, max_len=4096, warmup=5, seed=0, table_hf=table_train.TABLE_HF,
                                 table_on_disk=True, no_fp8=True, fit_check=False)
    rep = table_train.run(model, tok, args, "cpu", {})
    after = float(table_train.lesson_loss(model, ids, mask, "cpu")[0])
    check(after < before, f"lesson loss falls ({before:.3f} -> {after:.3f})")
    check(rep["rowsTouched"] > 0 and rep["rowsTouched"] < Tiny.ROWS, f"only rows the text reads are touched ({rep['rowsTouched']} of {Tiny.ROWS})")
    check(rep["anchorKl"] is not None, "the plain-text share ran with its KL")
    check(all(torch.equal(p.detach(), frozen[n]) for n, p in model.named_parameters() if n in frozen), "every other weight is unchanged")
    head, start = gguf_swap.safetensors_header(os.path.join(tmp, "table.safetensors"))
    trained = torch.from_numpy(gguf_swap.read_rows(os.path.join(tmp, "table.safetensors"), start, head[table_train.TABLE_GGUF], 0, Tiny.ROWS).copy())
    moved = (trained - stock.to(torch.bfloat16).float()).abs().sum(1) > 0
    check(int(moved.sum()) <= rep["rowsTouched"], "rows nobody read keep their stock value")
    return stock, trained


def test_fp8():
    model = Tiny().to(torch.bfloat16)
    x = torch.tensor([[9, 10, 11, 12]])
    want = model(x).logits.float()
    table_train.fp8_freeze(model, model.per_layer_table.weight, "cpu", min_size=1)
    got = model(x).logits.float()
    check(model.mix.weight is None and model.mix.weight_fp8.dtype == torch.float8_e4m3fn, "frozen weights are kept in FP8")
    check((got - want).abs().max() < 0.15 * want.abs().max(), "the FP8 model gives nearly the same output")


def test_swap(tmp, stock, trained):
    import gguf
    from gguf import quants

    T = gguf.GGMLQuantizationType
    w = gguf.GGUFWriter(os.path.join(tmp, "stock.gguf"), "qwen4exp")
    q = quants.quantize(stock.numpy(), T.Q8_0)
    w.add_tensor(table_train.TABLE_GGUF, q, raw_shape=q.shape, raw_dtype=T.Q8_0)
    w.add_tensor("blk.0.ffn_up.weight", np.random.RandomState(1).randn(8, 32).astype(np.float32))
    w.write_header_to_file()
    w.write_kv_data_to_file()
    w.write_tensors_to_file()
    w.close()
    gguf_swap.main(["--gguf", os.path.join(tmp, "stock.gguf"), "--table", os.path.join(tmp, "table.safetensors"), "--out", os.path.join(tmp, "trained.gguf"), "--report", os.path.join(tmp, "swap.json"), "--rows", "300"])
    r = json.load(open(os.path.join(tmp, "swap.json")))
    check(r["ok"] and r["othersSame"] == 1 and r["sameSize"], "the trained GGUF matches the stock file outside the table")
    t = next(x for x in gguf.GGUFReader(os.path.join(tmp, "trained.gguf")).tensors if x.name == table_train.TABLE_GGUF)
    back = quants.dequantize(t.data, t.tensor_type)
    check(np.abs(back - trained.numpy()).max() < 0.05, "the table reads back as trained (Q8_0)")


def test_import(tmp):
    d = os.path.join(tmp, "ds", "traces", "repo__x.1.func__abc")
    os.makedirs(d)
    ev = [
        {"type": "session", "cwd": "/testbed", "timestamp": "2026-12-08T22:54:57.929Z"},
        {"type": "message_end", "message": {"role": "user", "content": [{"type": "text", "text": "Fix the bug in parse()."}]}},
        {"type": "message_end", "message": {"role": "assistant", "content": [{"type": "thinking", "thinking": "wait actually hmm wait actually let me check"}, {"type": "toolCall", "id": "c1", "name": "read", "arguments": {"path": "/testbed/a.py", "offset": 3}}]}},
        {"type": "message_end", "message": {"role": "toolResult", "toolCallId": "c1", "toolName": "read", "content": [{"type": "text", "text": "def parse(): pass"}], "isError": False}},
        {"type": "message_end", "message": {"role": "assistant", "content": [{"type": "toolCall", "id": "c2", "name": "edit", "arguments": {"path": "/testbed/a.py", "edits": [{"oldText": "pass", "newText": "return 1"}, {"oldText": "a", "newText": "b"}]}}]}},
        {"type": "message_end", "message": {"role": "toolResult", "toolCallId": "c2", "toolName": "edit", "content": [{"type": "text", "text": "Edited."}], "isError": False}},
        {"type": "message_end", "message": {"role": "assistant", "content": [{"type": "toolCall", "id": "c3", "name": "bash", "arguments": {"command": "python -m pytest -q"}}]}},
        {"type": "message_end", "message": {"role": "toolResult", "toolCallId": "c3", "toolName": "bash", "content": [{"type": "text", "text": "5 passed in 0.1s"}], "isError": False}},
        {"type": "message_end", "message": {"role": "assistant", "content": [{"type": "text", "text": "Fixed parse()."}]}},
    ]
    open(os.path.join(d, "pi.jsonl"), "w").write("\n".join(json.dumps(e) for e in ev) + "\n")
    held = os.path.join(tmp, "held.jsonl")
    open(held, "w").write(json.dumps({"prompt": "Something else entirely"}) + "\n")
    out = os.path.join(tmp, "imp")
    table_lessons.main(["--traces", os.path.join(tmp, "ds"), "--out", out, "--report", os.path.join(tmp, "imp.json"), "--heldout", held, "--revision", "abc", "--val", "0"])
    r = json.load(open(os.path.join(tmp, "imp.json")))
    check(r["train"] == 0 and r["failedBy"].get("D4") == 1, "D4 fails long, wandering thinking without --teacher")
    table_lessons.main(["--traces", os.path.join(tmp, "ds"), "--out", out, "--report", os.path.join(tmp, "imp.json"), "--heldout", held, "--revision", "abc", "--val", "0", "--teacher"])
    r = json.load(open(os.path.join(tmp, "imp.json")))
    check(r["train"] == 1 and r["warnedBy"].get("D4") == 1, "teacher data turns D4 into a warning")
    l = json.loads(open(os.path.join(out, "lessons.jsonl")).readline())
    calls = [c["function"] for m in l["messages"] for c in m.get("tool_calls") or []]
    check([c["name"] for c in calls] == ["read_file", "edit_file", "run_command"], "tool names are mapped to Lightsmith's")
    e = json.loads(calls[1]["arguments"])
    check(e == {"path": "/testbed/a.py", "find": "pass", "replace": "return 1", "more": [{"find": "a", "replace": "b"}]}, "edit inputs are mapped")
    check(json.loads(calls[2]["arguments"]) == {"cmd": "bash", "args": ["-c", "python -m pytest -q"], "cwd": "/testbed"}, "bash becomes run_command")
    check(len(r["pin"]["sha256"]) == 64 and r["pin"]["revision"] == "abc", "the set is pinned")
    open(held, "w").write(json.dumps({"prompt": "Fix the bug in parse()."}) + "\n")
    table_lessons.main(["--traces", os.path.join(tmp, "ds"), "--out", out, "--report", os.path.join(tmp, "imp.json"), "--heldout", held, "--val", "0", "--teacher"])
    check(json.load(open(os.path.join(tmp, "imp.json")))["failedBy"].get("G3") == 1, "a held-out ask is never a lesson")


def main():
    tmp = tempfile.mkdtemp(prefix="table-selftest-")
    try:
        test_import(tmp)
        test_fp8()
        stock, trained = test_training(tmp)
        test_swap(tmp, stock, trained)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print(f"{'FAILED ' + str(len(FAILS)) if FAILS else 'all passed'}")
    return 1 if FAILS else 0


if __name__ == "__main__":
    sys.exit(main())
