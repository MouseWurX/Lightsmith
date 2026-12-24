# Checks every written facts jsonl against Lightwell's import limits and the multi-value trap.
import json, glob, sys
bad = 0
for f in sorted(glob.glob(sys.argv[1].rstrip('/') + '/*/facts/*.jsonl')):
    for n, l in enumerate(open(f), 1):
        e = json.loads(l)
        line = f"{e['thing']}: {e['property']} = {e['value']} {e['unit']}".strip()
        if len(line) > 900 or len(e["value"]) > 180:
            print(f"TOO LONG {f}:{n} line={len(line)} value={len(e['value'])}"); bad += 1
        if any(len(e[k].strip()) == 0 for k in ("thing", "property", "value")):
            print(f"EMPTY {f}:{n}"); bad += 1
    seen = {}
    for n, l in enumerate(open(f), 1):
        e = json.loads(l); k = (e["thing"].lower(), e["property"].lower(), e["scope"].lower())
        if k in seen and seen[k][0] != e["value"]:
            print(f"WOULD READ AS A DISAGREEMENT {f}:{seen[k][1]} and {n}: {k}"); bad += 1
        seen[k] = (e["value"], n)
# A subject pack must not carry a question's own answer: those go in lw-benchmark-answers.
import re
ans = {}
for f in glob.glob("/mnt/project-files/knowledge-library/bench/hle-verified/batches/*.jsonl"):
    for l in open(f):
        d = json.loads(l); ans[d["id"]] = str(d["answer"]).strip()
for f in sorted(glob.glob("/mnt/project-files/knowledge-library/bench/hle-verified/facts/*.jsonl")):
    for n, l in enumerate(open(f), 1):
        e = json.loads(l)
        if e["pack"] == "lw-benchmark-answers": continue
        t = " | ".join(e[k] for k in ("thing", "property", "value", "scope"))
        if re.search(r"\b(this|the) item|item's|benchmark answer|HLE-Verified", t):
            print(f"NAMES THE BENCHMARK {f}:{n}"); bad += 1
        a = ans.get(e["piece"].split("-")[-1], "")
        if re.fullmatch(r"\d[\d.,/]+", a) and re.search(r"(?<![\d.])" + re.escape(a) + r"(?![\d])", t):
            print(f"CARRIES THE ANSWER {f}:{n} {a}"); bad += 1
print("problems:", bad)
