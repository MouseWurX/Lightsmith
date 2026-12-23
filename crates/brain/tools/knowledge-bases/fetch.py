#!/usr/bin/env python3
"""Downloads what sources.txt lists:  python3 -I fetch.py <folder> [sources.txt]

Polite: one request at a time, 20 seconds apart, a refusal (any 4xx) is never asked again, and three failures in a
row stop the run. Files already here are skipped, so it is safe to run again. Uses curl; sends nothing but the
requests themselves."""
import os, subprocess, sys, time

GAP, MOST_FAILURES = 20, 3
AGENT = "Lightsmith-knowledge-pull/1.1 (one person, offline reading)"


def main(out, sources):
    row = failed = 0
    first = True
    with open(sources, encoding="utf-8") as f:
        items = [[x.strip() for x in l.split(" | ")] for l in f if l.strip() and not l.startswith("#")]
    for folder, name, url in items:
        file = os.path.join(out, folder, name)
        if os.path.exists(file):
            print("already here:", file, flush=True)
            continue
        os.makedirs(os.path.dirname(file), exist_ok=True)
        if not first:
            time.sleep(GAP)
        first = False
        got = subprocess.run(["curl", "-sSL", "--fail", "--proto", "=https", "--connect-timeout", "30", "-A", AGENT, "-o", file + ".part", "-w", "%{http_code}", url], capture_output=True, text=True)
        if got.returncode == 0:
            os.replace(file + ".part", file)
            row = 0
            print(f"got: {file} ({os.path.getsize(file):,} bytes)", flush=True)
            continue
        if os.path.exists(file + ".part"):
            os.remove(file + ".part")
        row, failed = row + 1, failed + 1
        print(f"failed: {url} ({got.stdout or 0}; {got.stderr.strip()})", flush=True)
        if row >= MOST_FAILURES:
            sys.exit(f"stopped: {row} failures in a row")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2] if len(sys.argv) == 3 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "sources.txt"))
