#!/usr/bin/env python3
"""Writes the Star Citizen weak-spot quiz (quiz.jsonl) from TACCO's fact file.

    python3 make_quiz.py SHIPS.jsonl OUT.jsonl [COUNT]

Questions use only fields the game install confirmed against the wiki (docs/handoffs/knowledge-star-citizen.md):
maker, cargo, SCM and top speed, full crew (every seat filled) and quantum fuel. The pick is seeded, so the same file always gives
the same quiz. Each line: id, question, answer (text), number (or null), fact (the fact id it came from).
"""
import json
import random
import re
import sys


def grab(text, pattern):
    m = re.search(pattern, text)
    return m.group(1).replace(",", "") if m else None


def questions(f):
    t, name = f["text"], f["title"].rsplit(" (", 1)[0]
    maker = f["title"].rsplit(" (", 1)[1].rstrip(")")
    out = [("maker", f"Which company makes the {name} in Star Citizen?", maker, None)]
    cargo = grab(t, r"Cargo: ([\d,.]+) SCU")
    if cargo:
        out.append(("cargo", f"How much cargo, in SCU, does the {name} carry in Star Citizen?", f"{cargo} SCU", float(cargo)))
    scm = grab(t, r"Speed: ([\d,.]+) m/s in SCM")
    top = grab(t, r"SCM, ([\d,.]+) m/s at most")
    if scm:
        out.append(("scm", f"What is the SCM speed of the {name} in Star Citizen, in m/s?", f"{scm} m/s", float(scm)))
    if top:
        out.append(("max", f"What is the top speed of the {name} in Star Citizen, in m/s?", f"{top} m/s", float(top)))
    crew = grab(t, r"[Cc]rew: (\d+)")
    if crew:
        out.append(("crew", f"How many crew does it take to fill every seat on the {name} in Star Citizen?", crew, float(crew)))
    qf = grab(t, r"Quantum fuel: ([\d,.]+) SCU")
    if qf:
        out.append(("quantum", f"How much quantum fuel, in SCU, does the {name} hold in Star Citizen?", f"{qf} SCU", float(qf)))
    return out


def main(argv):
    if len(argv) not in (3, 4):
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    count = int(argv[3]) if len(argv) == 4 else 100
    facts = [json.loads(l) for l in open(argv[1], encoding="utf-8") if l.strip()]
    pool = [(f, q) for f in facts for q in questions(f)]
    rng = random.Random(4103)
    # Spread across kinds: shuffle, then take round-robin by kind so no single field dominates.
    by_kind = {}
    for f, q in rng.sample(pool, len(pool)):
        by_kind.setdefault(q[0], []).append((f, q))
    picked, kinds = [], sorted(by_kind)
    while len(picked) < count and any(by_kind.values()):
        for k in kinds:
            if by_kind[k] and len(picked) < count:
                picked.append(by_kind[k].pop())
    with open(argv[2], "w", encoding="utf-8", newline="\n") as fh:
        for i, (f, (kind, q, a, n)) in enumerate(picked, 1):
            fh.write(json.dumps({"id": f"q{i:03d}", "kind": kind, "question": q, "answer": a, "number": n, "fact": f["id"]}) + "\n")
    print(f"{len(picked)} questions written to {argv[2]}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
