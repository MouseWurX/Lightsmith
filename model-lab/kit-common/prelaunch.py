# kit-common/prelaunch.py (Nov 30): before any rental, print every row's real settings and refuse a launch that doesn't
# match the kit's declared intent (intent.txt). The settings come from the pod script's own row_settings function (the
# same code the run uses), so this check can't drift from what runs.
#   stdin: one TSV line per row: name repo rev file bytes sha flags effort look_closer fold keep sets
#   argv: intent.txt (key=value lines: effort, look_closer, fold_vllm, keep, cap_usd, and optional allow_unpinned=<row prefix>)
import sys, re
intent = {}
for l in open(sys.argv[1]):
    l = l.split('#')[0].strip()
    if '=' in l: k, v = l.split('=', 1); intent[k.strip()] = v.strip()
cap = sys.argv[2] if len(sys.argv) > 2 else ''
rows = [l.rstrip('\n').split('\t') for l in sys.stdin if l.strip()]
bad = []
print(f"{'row':<16} {'effort':<8} {'look':<5} {'fold':<5} {'keep':<7} model (file, sha)")
for r in rows:
    name, repo, rev, file, nbytes, sha, flags, eff, look, fold, keep, sets = (r + [''] * 12)[:12]
    vllm = flags.startswith('vllm')
    model = f"{repo}@{rev[:12]}" + ('' if vllm else f" {file} sha {sha[:12] or 'NONE'}")
    print(f"{name:<16} {eff:<8} {look:<5} {fold:<5} {keep:<7} {model}")
    print(f"{'':<16} sets: {sets}")
    want = {'effort': eff, 'look_closer': look, 'keep': keep}
    for k, v in want.items():
        if k in intent and intent[k] != v: bad.append(f"{name}: {k} is {v}, the kit says {intent[k]}")
    if vllm and intent.get('fold_vllm', 'on') == 'on' and fold != 'on': bad.append(f"{name}: a vLLM row without --fold-system on")
    # a convert:<TYPE> row makes its file on the pod from the pinned commit, so the commit is its pin; the made file's
    # sha256 is written to the row's sha256.txt (Dec 1, gemma-fix)
    conv = file.startswith('convert:')
    if conv and not re.fullmatch(r'[0-9a-f]{40}', rev): bad.append(f"{name}: a convert row needs a pinned commit")
    if not vllm and not conv and not re.fullmatch(r'[0-9a-f]{64}', sha): bad.append(f"{name}: no sha256 for the model file")
    if not re.fullmatch(r'[0-9a-f]{40}', rev) and not rev.startswith('/'):
        if any(name.startswith(p) for p in intent.get('allow_unpinned', '').split(',') if p): print(f"{'':<16} note: revision '{rev}' is not a commit; the commit used is written to sha256.txt at download (allowed by intent.txt)")
        else: bad.append(f"{name}: revision '{rev}' is not a pinned commit")
c = intent.get('cap_usd')
print(f"cap: {cap or 'not given'} (kit says {c or 'nothing'})")
if c and cap and float(cap) > float(c): bad.append(f"cap ${cap} is over the kit's ${c}")
if not rows: bad.append('no rows')
if bad:
    print('PRELAUNCH REFUSED:'); [print('  ' + b) for b in bad]; sys.exit(1)
print(f'PRELAUNCH OK: {len(rows)} rows match intent.txt')
