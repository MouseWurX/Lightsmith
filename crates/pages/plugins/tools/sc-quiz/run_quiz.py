#!/usr/bin/env python3
"""Runs the Star Citizen weak-spot quiz against a model server that is already running (Lamplight started by
Lightsmith, or any OpenAI-style server). It starts and stops nothing.

    python3 run_quiz.py URL MODEL QUIZ.jsonl SHIPS.jsonl OUT.jsonl

Each question is asked twice: once alone, once with the top 5 facts from a keyword lookup over SHIPS.jsonl (the
same BM25 shape as brain/src/knowledge.rs), placed after the question so the prompt's start stays the same. Prints
the score per kind for both, and writes every answer to OUT.jsonl. Rules kept: connect time limit only (no limit
on the whole request), /health checked first, reasoning_effort "low" sent on every request (never the maximum).
Each answer is written with its time, whether it was cut off, and any thinking text.
Only the standard library is used.
"""
import http.client
import json
import math
import re
import sys
import time
import urllib.parse

STOP = set("a an and are as at be by can do does for from how i in is it its me much my of on or the this to what "
           "when where which who why with you".split())


def words(text):
    out = []
    for raw in re.split(r"[^\w\-.']+", text):
        w = raw.strip("-.'").lower().replace("'", "")
        if not w:
            continue
        parts = [p for p in re.split(r"[-.]", w) if p]
        if len(parts) > 1:
            out.append("".join(parts))
        out += [p for p in parts if p not in STOP]
    return out


class Shelf:
    def __init__(self, facts):
        self.facts, self.tf, self.lens, self.df = facts, [], [], {}
        for f in facts:
            tf = {}
            for field, weight in ((f["title"], 2), (f.get("topic", ""), 1), (f["text"], 1)):
                for w in words(field):
                    tf[w] = tf.get(w, 0) + weight
            for w in tf:
                self.df[w] = self.df.get(w, 0) + 1
            self.tf.append(tf)
            self.lens.append(sum(tf.values()))
        self.avg = sum(self.lens) / max(len(self.lens), 1)

    def lookup(self, q, n=5):
        qs, total, hits = sorted(set(words(q))), len(self.facts), []
        for i, tf in enumerate(self.tf):
            s = 0.0
            for w in qs:
                if w in tf:
                    idf = math.log((total - self.df[w] + 0.5) / (self.df[w] + 0.5) + 1)
                    f = tf[w]
                    s += idf * f * 2.2 / (f + 1.2 * (0.25 + 0.75 * self.lens[i] / max(self.avg, 1)))
            if s > 0:
                hits.append((s, i))
        hits.sort(key=lambda h: (-h[0], h[1]))
        return [self.facts[i] for _, i in hits[:n]]


def post(url, path, body):
    u = urllib.parse.urlparse(url)
    conn = http.client.HTTPConnection(u.hostname, u.port or 80, timeout=10)
    conn.connect()
    conn.sock.settimeout(None)  # connect time limit only
    data = json.dumps(body).encode() if body is not None else None
    conn.request("POST" if data else "GET", path, body=data, headers={"Content-Type": "application/json"})
    r = conn.getresponse()
    raw = r.read()
    conn.close()
    return r.status, raw


def ask(url, model, prompt):
    # Effort only: Qwen 4 refuses reasoning_effort together with enable_thinking (found on npc, Dec 8). No token cap,
    # so a long think isn't cut; whether it was cut is recorded anyway.
    body = {"model": model, "messages": [{"role": "user", "content": prompt}], "temperature": 0, "reasoning_effort": "low"}
    t0 = time.time()
    status, raw = post(url, "/v1/chat/completions", body)
    if status != 200:
        raise RuntimeError(f"server answered {status}: {raw[:200]!r}")
    choice = json.loads(raw)["choices"][0]
    msg = choice.get("message", {})
    return {"reply": msg.get("content") or "", "thinking": msg.get("reasoning_content") or "",
            "cut": choice.get("finish_reason") == "length", "seconds": round(time.time() - t0, 2)}


NUMBER_WORDS = {"zero": 0, "no": 0, "one": 1, "single": 1, "two": 2, "three": 3, "four": 4, "five": 5, "six": 6,
                "seven": 7, "eight": 8, "nine": 9, "ten": 10, "eleven": 11, "twelve": 12}


def right(q, reply):
    if q["number"] is not None and q["number"] <= 12:
        for w in re.findall(r"[a-z]+", reply.lower()):
            if NUMBER_WORDS.get(w) == q["number"] and w != "no":
                return True
    if q["number"] is None:
        first = q["answer"].split()[0].lower()
        return first in reply.lower()
    for m in re.findall(r"\d[\d,]*\.?\d*", reply):
        try:
            v = float(m.replace(",", ""))
        except ValueError:
            continue
        if abs(v - q["number"]) <= max(0.02 * q["number"], 0.05):
            return True
    return False


def main(argv):
    if len(argv) != 6:
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    url, model, quiz_f, ships_f, out_f = argv[1:]
    status, _ = post(url, "/health", None)
    if status != 200:
        print(f"{url}/health answered {status}; is the server running?", file=sys.stderr)
        return 1
    quiz = [json.loads(l) for l in open(quiz_f, encoding="utf-8") if l.strip()]
    shelf = Shelf([json.loads(l) for l in open(ships_f, encoding="utf-8") if l.strip()])
    score = {"alone": {}, "lookup": {}}
    found = 0
    start = time.time()
    with open(out_f, "w", encoding="utf-8", newline="\n") as fh:
        for q in quiz:
            facts = shelf.lookup(q["question"])
            found += any(f["id"] == q["fact"] for f in facts)
            notes = "\n".join(f"- {f['title']} (patch {f['patch']}): {f['text']}" for f in facts)
            for mode, prompt in (("alone", q["question"] + " Answer in one short sentence."),
                                 ("lookup", q["question"] + " Answer in one short sentence.\n\nFacts found by lookup:\n" + notes)):
                got = ask(url, model, prompt)
                ok = right(q, got["reply"])
                k = score[mode].setdefault(q["kind"], [0, 0])
                k[0] += ok
                k[1] += 1
                fh.write(json.dumps({"id": q["id"], "mode": mode, "right": ok, **got}) + "\n")
    print(f"model {model}, {len(quiz)} questions, {time.time() - start:.0f} s; lookup found the right fact for {found}/{len(quiz)}")
    for mode in ("alone", "lookup"):
        tot = [sum(v[0] for v in score[mode].values()), sum(v[1] for v in score[mode].values())]
        parts = ", ".join(f"{k} {v[0]}/{v[1]}" for k, v in sorted(score[mode].items()))
        print(f"{mode:7s} {tot[0]}/{tot[1]}  ({parts})")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
