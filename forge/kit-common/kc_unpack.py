# kit-common/kc_unpack.py LIVE_DIR MIRROR_DIR (Dec 3 2026). Laptop side of safety.sh's incremental live pack.
# LIVE_DIR is the pulled copy of the pod's $OUT.live folder (manifest.txt + NNNNNN.tgz). Applies every delta not yet
# applied, in order, into MIRROR_DIR: whole files are written as they are; <path>.from-<offset> chunks are written at
# that byte offset of <path> (append-only files). Checks each delta's sha256 against the manifest first and stops at
# the first missing or bad one, so a half-pulled delta is never applied. Safe to run after every pull.
# Prints the applied count and the manifest sha256, which must equal the pod's $OUT.live.sha (or $OUT.done) before
# the laptop deletes the pod. Exit 0 = up to date, 2 = a delta is missing or bad (pull again).
import hashlib, os, re, sys, tarfile

live, mirror = sys.argv[1], sys.argv[2]
os.makedirs(mirror, exist_ok=True)
state = os.path.join(mirror, '.kc-applied')
done = set(open(state).read().split()) if os.path.exists(state) else set()
man = os.path.join(live, 'manifest.txt')
rows = [l.split() for l in open(man, encoding='utf-8') if l.strip()] if os.path.exists(man) else []
root = os.path.realpath(mirror)

def safe(name):
    p = os.path.realpath(os.path.join(root, name.lstrip('/\\')))
    if not (p == root or p.startswith(root + os.sep)):
        raise SystemExit(f'kc_unpack: refused unsafe path {name}')
    return p

applied = 0
for r in rows:
    name, sha = r[0], r[1]
    if name in done:
        continue
    path = os.path.join(live, name)
    if not os.path.exists(path) or hashlib.sha256(open(path, 'rb').read()).hexdigest() != sha:
        print(f'kc_unpack: {name} missing or bad; pull again'); sys.exit(2)
    with tarfile.open(path, 'r:gz') as t:
        for m in t.getmembers():
            if not m.isfile():
                continue
            data = t.extractfile(m).read()
            c = re.match(r'^(.*)\.from-(\d+)$', m.name)
            if c:
                dest, off = safe(c.group(1)), int(c.group(2))
                os.makedirs(os.path.dirname(dest), exist_ok=True)
                with open(dest, 'r+b' if os.path.exists(dest) else 'wb') as f:
                    f.truncate(off) if os.path.getsize(dest) >= off else None
                    f.seek(off); f.write(data)
            else:
                dest = safe(m.name)
                os.makedirs(os.path.dirname(dest), exist_ok=True)
                with open(dest, 'wb') as f:
                    f.write(data)
    done.add(name); applied += 1
    with open(state, 'a') as f:
        f.write(name + '\n')

msha = hashlib.sha256(open(man, 'rb').read()).hexdigest() if os.path.exists(man) else 'none'
print(f'kc_unpack: applied {applied} new delta(s), {len(done)} total; manifest sha {msha}')
