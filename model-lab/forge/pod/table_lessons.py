#!/usr/bin/env python3
"""Outside agent traces -> Lab lessons, for word-table training (Models spec word-table-train.md, "Lessons").

    python3 table_lessons.py --traces <dataset folder> --out <folder> --report import.json
        [--map table-tools.json] [--teacher] [--heldout held-out.jsonl,...] [--revision <commit>] [--val 0.1]

Reads every traces/<task>/pi.jsonl (the Pi agent's session file, as in HF inference-optimization/Ergo-MXFP4-agentic-
traces), renames each tool call to Lightsmith's own coding tools through the tool-name map (table-tools.json), and
scores the result with the lesson scorer's rules that code can check (Bob app/model-lab/lesson-scorer.mjs):

  C1  a call to a tool the map doesn't know           C2  a call whose inputs miss a required field
  C3  the same call twice in a row                    D1  no final answer
  D4  thinking second-guesses itself more than 3 times, or runs past 900 words
  G1  made in the poisoned 8 to 14 November window    G3  the first ask matches a held-out job
  T1  the trace's last test run did not pass (or it ran no tests)

--teacher (teacher data): D4 becomes a warning, not a fail, because a teacher's long thinking is its style, not a
mistake. Every other rule stands. Patches are not re-run here (that needs each repo's SWE-smith image); T1 trusts the
trace's own last test run, and the report says so.

Writes lessons.jsonl (train) and val.jsonl (about --val of the tasks, by a hash of the task id, for early stopping
only), toolsets.json, and the report: the dataset pin (revision, sha256 of every trace file and of the whole set),
counts by rule, token-free size (characters), and a table for the Lab. Prints progress and step lines
(docs/lab-recipes.md).
"""
import argparse
import hashlib
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
WANDER = re.compile(r"\b(wait|actually|hmm+|hold on|on second thought|let me re-?(think|check|consider|read)|no,? (wait|actually))\b", re.I)
TEST_CMD = re.compile(r"\b(pytest|py\.test|unittest|nosetests|tox|python[0-9.]* -m (pytest|unittest|nose))\b")
TEST_BAD = re.compile(r"\b(FAILED|ERRORS?\b|failed|error:|Traceback \(most recent call last\))")
TEST_GOOD = re.compile(r"\b(\d+ passed|OK\b|Ran \d+ tests?)")
POISON = ("2026-11-08", "2026-11-14")
MIN_INSIDE = 6


def say(kind, text):
    print(f"{kind} {text}", flush=True)


def sha256_file(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def norm(s):
    return re.sub(r"\W+", " ", str(s or "").lower()).strip()


def ask_key(s):
    return norm(s)[:200]


def load_heldout(files):
    keys, asks = set(), []
    for f in [x for x in files.split(",") if x]:
        if not os.path.exists(f):
            continue
        for line in open(f, encoding="utf-8"):
            try:
                l = json.loads(line)
            except json.JSONDecodeError:
                continue
            q = next((m.get("content") for m in l.get("messages") or [] if m.get("role") == "user"), None) or l.get("prompt") or l.get("ask")
            if isinstance(q, str) and q.strip():
                keys.add(ask_key(q))
                if len(norm(q).split()) >= MIN_INSIDE:
                    asks.append(norm(q))
    return keys, asks


def text_of(content):
    if isinstance(content, str):
        return content
    return "".join(p.get("text", "") for p in content or [] if isinstance(p, dict) and p.get("type") == "text")


def map_args(spec, args, cwd):
    out = {}
    for k, v in spec.get("args", {}).items():
        if isinstance(v, list):
            vals = [map_value(x, args, cwd) for x in v]
            if any(x is None for x in vals):
                continue
            out[k] = vals
        else:
            x = map_value(v, args, cwd)
            if x is not None:
                out[k] = x
    return out


def map_value(v, args, cwd):
    if v.startswith("="):
        return v[1:]
    if v == "@cwd":
        return cwd
    return args.get(v)


def edit_args(mapped):
    """Pi's edit takes edits[{oldText, newText}]; edit_file takes find, replace and more[{find, replace}]."""
    edits = mapped.pop("edits", None)
    if isinstance(edits, list) and edits:
        pairs = [{"find": e.get("oldText", ""), "replace": e.get("newText", "")} for e in edits if isinstance(e, dict)]
        if pairs:
            mapped["find"], mapped["replace"] = pairs[0]["find"], pairs[0]["replace"]
            if pairs[1:]:
                mapped["more"] = pairs[1:]
    return mapped


def read_pi(path, tmap):
    """A Pi session file as lesson messages; unknown tools are kept by name so C1 can fail them."""
    cwd, msgs, names = "/testbed", [], {}
    for line in open(path, encoding="utf-8"):
        try:
            e = json.loads(line)
        except json.JSONDecodeError:
            continue
        if e.get("type") == "session" and e.get("cwd"):
            cwd = e["cwd"]
        if e.get("type") != "message_end":
            continue
        m = e.get("message") or {}
        role = m.get("role")
        if role == "user":
            msgs.append({"role": "user", "content": text_of(m.get("content"))})
        elif role == "assistant":
            think, words, calls = [], [], []
            for p in m.get("content") or []:
                t = p.get("type")
                if t == "thinking":
                    think.append(p.get("thinking", ""))
                elif t == "text":
                    words.append(p.get("text", ""))
                elif t == "toolCall":
                    spec = tmap.get(p.get("name"))
                    args = p.get("arguments") if isinstance(p.get("arguments"), dict) else {}
                    if spec and spec.get("to") == "drop":
                        continue
                    name = spec["to"] if spec else p.get("name", "")
                    a = map_args(spec, args, cwd) if spec else args
                    if name == "edit_file":
                        a = edit_args(a)
                    names[p.get("id")] = name
                    calls.append({"id": p.get("id"), "type": "function", "function": {"name": name, "arguments": json.dumps(a, ensure_ascii=False)}})
            a = {"role": "assistant", "content": "\n".join(words).strip(), "set": "coding"}
            if any(think):
                a["reasoning"] = "\n".join(x for x in think if x).strip()
            if calls:
                a["tool_calls"] = calls
            msgs.append(a)
        elif role == "toolResult":
            if m.get("toolCallId") in names:
                msgs.append({"role": "tool", "tool_call_id": m.get("toolCallId"), "name": names[m["toolCallId"]], "content": text_of(m.get("content")), "error": bool(m.get("isError"))})
    return msgs, cwd


def last_test(msgs):
    """Whether the trace's last test run passed: True, False, or None when it ran none."""
    results = {m.get("tool_call_id"): m for m in msgs if m["role"] == "tool"}
    last = None
    for m in msgs:
        for c in m.get("tool_calls") or []:
            try:
                a = json.loads(c["function"]["arguments"])
            except json.JSONDecodeError:
                continue
            cmd = " ".join(str(x) for x in (a.get("args") or [])) if c["function"]["name"] == "run_command" else ""
            if TEST_CMD.search(cmd):
                last = results.get(c.get("id"))
    if last is None:
        return None
    out = last.get("content") or ""
    if last.get("error") or TEST_BAD.search(out):
        return False
    return bool(TEST_GOOD.search(out)) or not out.strip()


def score(lesson, required, heldout, teacher):
    """(fails, warns): lists of (rule, why)."""
    fails, warns = [], []
    msgs = lesson["messages"]
    made = lesson.get("made", "")[:10]
    if made and POISON[0] <= made <= POISON[1]:
        fails.append(("G1", "made in the poisoned 8 to 14 November window"))
    ask = next((m["content"] for m in msgs if m["role"] == "user"), "")
    keys, asks = heldout
    na = norm(ask)
    if ask_key(ask) in keys or any(h in na for h in asks):
        fails.append(("G3", "the first ask matches a held-out job"))
    prev = None
    for m in msgs:
        for c in m.get("tool_calls") or []:
            n = c["function"]["name"]
            if n not in required:
                fails.append(("C1", f"calls {n or 'a tool with no name'}, which the tool map doesn't offer"))
                continue
            a = json.loads(c["function"]["arguments"])
            miss = [k for k in required[n] if k not in a]
            if miss:
                fails.append(("C2", f"the {n} call misses {', '.join(miss)}"))
            key = (n, c["function"]["arguments"])
            if key == prev:
                fails.append(("C3", f"calls {n} twice in a row with the same inputs"))
            prev = key
    final = next((m for m in reversed(msgs) if m["role"] == "assistant"), None)
    if not final or final.get("tool_calls") or not (final.get("content") or "").strip():
        fails.append(("D1", "no final answer"))
    thinking = "\n".join(m.get("reasoning", "") for m in msgs if m["role"] == "assistant")
    wander, words = len(WANDER.findall(thinking)), len(thinking.split())
    d4 = f"the thinking second-guesses itself {wander} times" if wander > 3 else f"the thinking runs to {words} words" if words > 900 else ""
    if d4:
        (warns if teacher else fails).append(("D4", d4))
    t = last_test(msgs)
    if t is not True:
        fails.append(("T1", "ran no tests" if t is None else "its last test run did not pass"))
    return fails, warns


def is_val(task, share):
    return int(hashlib.sha256(task.encode()).hexdigest()[:8], 16) / 0xFFFFFFFF < share


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--traces", required=True, help="the dataset folder (holds traces/<task>/pi.jsonl)")
    ap.add_argument("--out", required=True)
    ap.add_argument("--report", required=True)
    ap.add_argument("--map", default=os.path.join(HERE, "table-tools.json"))
    ap.add_argument("--format", default="pi")
    ap.add_argument("--teacher", action="store_true", help="teacher data: D4 (long thinking) warns instead of failing")
    ap.add_argument("--heldout", default="", help="held-out job files, comma separated")
    ap.add_argument("--revision", default="", help="the dataset's commit, for the pin")
    ap.add_argument("--source", default="hf:inference-optimization/Ergo-MXFP4-agentic-traces")
    ap.add_argument("--val", type=float, default=0.1)
    a = ap.parse_args(argv)

    m = json.load(open(a.map, encoding="utf-8"))
    tmap = m["from"].get(a.format)
    if tmap is None:
        raise SystemExit(f"The tool map has no block for {a.format} traces.")
    required = {t["function"]["name"]: t["function"]["parameters"].get("required", []) for t in m["tools"]}
    heldout = load_heldout(a.heldout)
    root = os.path.join(a.traces, "traces")
    tasks = sorted(d for d in os.listdir(root) if os.path.isfile(os.path.join(root, d, "pi.jsonl"))) if os.path.isdir(root) else []
    if not tasks:
        raise SystemExit(f"No traces found in {root}.")
    os.makedirs(a.out, exist_ok=True)
    say("step", f"Importing {len(tasks)} traces")
    pins, counts, warn_counts, kept, val, chars = {}, {}, {}, 0, 0, 0
    whole = hashlib.sha256()
    with open(os.path.join(a.out, "lessons.jsonl"), "w", encoding="utf-8") as tr, open(os.path.join(a.out, "val.jsonl"), "w", encoding="utf-8") as vf:
        for i, task in enumerate(tasks):
            p = os.path.join(root, task, "pi.jsonl")
            pins[task] = sha256_file(p)
            whole.update(f"{task} {pins[task]}\n".encode())
            msgs, _ = read_pi(p, tmap)
            lesson = {"idea": task, "messages": msgs, "source": a.source, "version": a.revision, "made": "", "job": "codefix", "think": True, "family": "qwen", "teacher": bool(a.teacher)}
            stamp = re.search(r'"timestamp":"(\d{4}-\d\d-\d\d)', open(p, encoding="utf-8").readline())
            lesson["made"] = stamp.group(1) if stamp else ""
            fails, warns = score(lesson, required, heldout, a.teacher)
            for x in msgs:
                x.pop("error", None)
            for r, _ in fails:
                counts[r] = counts.get(r, 0) + 1
            for r, _ in warns:
                warn_counts[r] = warn_counts.get(r, 0) + 1
            if not fails:
                if warns:
                    lesson["warnings"] = [f"{r}: {w}" for r, w in warns]
                line = json.dumps(lesson, ensure_ascii=False)
                chars += len(line)
                if is_val(task, a.val):
                    vf.write(line + "\n")
                    val += 1
                else:
                    tr.write(line + "\n")
                    kept += 1
            say("progress", f"{(i + 1) / len(tasks):.4f}")
    json.dump({"coding": {"system": m["system"], "tools": m["tools"]}}, open(os.path.join(a.out, "toolsets.json"), "w"), indent=1)
    failed = len(tasks) - kept - val
    rows = [[r, counts.get(r, 0), warn_counts.get(r, 0)] for r in ["G1", "G3", "C1", "C2", "C3", "D1", "D4", "T1"]]
    report = {
        "pin": {"source": a.source, "revision": a.revision, "sha256": whole.hexdigest(), "files": pins},
        "teacher": bool(a.teacher),
        "traces": len(tasks), "train": kept, "val": val, "failed": failed, "characters": chars,
        "failedBy": counts, "warnedBy": warn_counts,
        "patchesRerun": False,
        "summary": [
            f"{kept + val} of {len(tasks)} traces kept: {kept} to train on, {val} to check against.",
            f"Rule D4 (long thinking) is a warning for this set (teacher data)." if a.teacher else "Rule D4 (long thinking) fails lessons in this set.",
            "Patches were not re-run; a trace counts as passing when its own last test run passed.",
            f"Set pinned at {a.revision or 'an unnamed revision'}, sha256 {whole.hexdigest()[:16]}.",
        ],
        "table": {"head": ["Rule", "Failed", "Warned"], "rows": rows},
    }
    json.dump(report, open(a.report, "w"), indent=1)
    return 0


if __name__ == "__main__":
    sys.exit(main())
