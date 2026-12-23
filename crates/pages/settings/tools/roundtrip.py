#!/usr/bin/env python3
"""Round-trip check of Lightsmith's settings route map against a running Node brain.

  python3 -I roundtrip.py --port 7791 --routes ROUTES.json [--keys k1,k2 | --keys-file F] [--catalog CATALOG.json]

For each catalog key: read it, write a different value, read it back, then put the original back. Prints one line per
key (PASS, FAIL, SKIP with the reason) and a summary. The rules for the route map are in pages/settings/ROUTES.md.
"""
import argparse, copy, json, os, sys, tempfile, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, '..', '..', '..'))


def http(port, method, path, body=None, ok=''):
    data = None if body is None else json.dumps(body).encode()
    h = {'content-type': 'application/json', 'x-bob': '1', **({'x-bob-privacy-ok': ok} if ok else {})}
    req = urllib.request.Request(f'http://127.0.0.1:{port}{path}', data=data, method=method, headers=h)
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            return r.status, json.loads(r.read() or b'null')
    except urllib.error.HTTPError as e:
        try: return e.code, json.loads(e.read() or b'null')
        except Exception: return e.code, None


def subst(t, key, rest, v):
    if isinstance(t, str):
        if t == '$v': return v
        return t.replace('{rest}', rest).replace('{key}', key)
    if isinstance(t, list): return [subst(x, key, rest, v) for x in t]
    if isinstance(t, dict): return {subst(k, key, rest, v): subst(x, key, rest, v) for k, x in t.items()}
    return t


def nested(path, v):
    out = v
    for p in reversed(path.split('.')): out = {p: out}
    return out


def dig(d, path):
    parts = path.split('.') if path else []
    for i, p in enumerate(parts):
        rest = '.'.join(parts[i:])
        if isinstance(d, dict) and len(parts) - i > 1 and rest in d: return d[rest]  # a flat key with dots in it
        if isinstance(d, dict) and p in d: d = d[p]
        elif isinstance(d, list) and p.isdigit() and int(p) < len(d): d = d[int(p)]
        else: return KeyError
    return d


def resolve(routes, key):
    e, rest = None, key
    if key in routes.get('keys', {}): e = routes['keys'][key]
    else:
        for p in routes.get('prefixes', []):
            if key.startswith(p['prefix']): e, rest = p, key[len(p['prefix']):]; break
    e = dict(e or {})
    d = routes.get('default', {})
    e.setdefault('get', d.get('get', '/api/settings'))
    e.setdefault('post', d.get('post', '/api/settings'))
    e.setdefault('read', '{rest}' if 'prefix' in e else key)
    e['read'] = e['read'].replace('{rest}', rest).replace('{key}', key)
    e['_rest'] = rest
    return e


def to_brain(e, v):
    for a, b in e.get('map', []):
        if a == v: return b
    return v


def from_brain(e, v):
    for a, b in e.get('map', []):
        if b == v: return a
    return v


def read(port, e):
    st, body = http(port, 'GET', e['get'])
    if st != 200: return KeyError
    v = dig(body, e['read'])
    if v is KeyError and 'absent' in e: v = e['absent']  # left out of the answer until saved, or while off
    return v if v is KeyError else from_brain(e, v)


def merge(base, over):
    if isinstance(base, dict) and isinstance(over, dict):
        out = dict(base)
        for k, v in over.items(): out[k] = merge(base.get(k), v)
        return out
    return copy.deepcopy(over)


def write(port, e, key, v):
    bv = to_brain(e, v)
    body = subst(e['write'], key, e['_rest'], bv) if 'write' in e else nested(key, bv)
    w = e.get('whole')
    if w:  # the route rebuilds the whole object: send the current one with the change in it
        cur = dig(http(port, 'GET', e['get'])[1], w['from'])
        at = w['at'].split('.')
        holder = body
        for p in at[:-1]: holder = holder[p]
        holder[at[-1]] = merge(cur if isinstance(cur, dict) else {}, holder[at[-1]])
    st, out = http(port, e.get('method', 'POST'), e['post'], body)
    if st == 428 and isinstance(out, dict) and out.get('privacy'):  # the page shows the privacy card; here it is confirmed
        st, out = http(port, e.get('method', 'POST'), e['post'], body, ','.join(c['id'] for c in out['privacy']))
    return st, out


def runtime_options(port, e):
    o = e.get('options')
    if not o: return None
    st, body = http(port, 'GET', o['get'])
    items = dig(body, o.get('path', ''))
    if not isinstance(items, list): return []
    return [i.get(o['value']) if o.get('value') and isinstance(i, dict) else i for i in items]


def other(s, cur, opts=None):
    t = s['type']
    if t == 'switch': return not bool(cur)
    if t in ('list', 'lines', 'multiselect') or s.get('multiple'): return KeyError
    if t in ('text',): return 'lightsmith-check' if cur != 'lightsmith-check' else 'lightsmith-check-2'
    if t == 'number': return (cur + 1) if isinstance(cur, (int, float)) and not isinstance(cur, bool) else 7
    if t == 'path': return tempfile.mkdtemp(prefix='lightsmith-check-')
    if t == 'secret': return 'lightsmith-check-secret'
    if t == 'select':
        for o in (opts if opts is not None else s.get('options') or []):
            if o != cur: return o
    return KeyError


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--port', type=int, default=7791)
    ap.add_argument('--routes', default=os.path.join(ROOT, 'pages', 'settings', 'routes.json'))
    ap.add_argument('--catalog', default=os.path.join(ROOT, 'ui', 'settings-catalog.json'))
    ap.add_argument('--keys', default='')
    ap.add_argument('--keys-file', default='')
    a = ap.parse_args()
    cat = {s['key']: s for s in json.load(open(a.catalog))['settings']}
    routes = json.load(open(a.routes))
    keys = [k for k in a.keys.split(',') if k] or (open(a.keys_file).read().split() if a.keys_file else list(cat))
    n = {'PASS': 0, 'FAIL': 0, 'SKIP': 0}
    for k in keys:
        s, e = cat.get(k), resolve(routes, k)
        if s is None: print(f'FAIL {k}: not in the catalog'); n['FAIL'] += 1; continue
        why = e.get('skip') or ('action' if s['type'] == 'action' or 'action' in e else '') or ('kept by Lightsmith' if e.get('local') else '')
        if why: print(f'SKIP {k}: {why}'); n['SKIP'] += 1; continue
        if e['get'].startswith('/api/core/') and http(a.port, 'GET', e['get'])[0] == 404:
            print(f'SKIP {k}: {e["get"]} is served by bob-core, not by Node alone'); n['SKIP'] += 1; continue
        cur = read(a.port, e)
        if cur is KeyError: print(f'FAIL {k}: {e["read"]} not in GET {e["get"]}'); n['FAIL'] += 1; continue
        want = other(s, cur, runtime_options(a.port, e))
        if want is KeyError and (s['type'] in ('list', 'lines', 'multiselect') or s.get('multiple')): print(f'SKIP {k}: list value, checked by hand'); n['SKIP'] += 1; continue
        if want is KeyError: print(f'FAIL {k}: no other value to try (type {s["type"]}, now {cur!r})'); n['FAIL'] += 1; continue
        st, body = write(a.port, e, k, want)
        got = read(a.port, e)
        check = e.get('writeOnly')
        if check:  # secrets: the brain never sends them back; a flag says it is saved
            ok = st == 200 and dig(http(a.port, 'GET', check.get('get', e['get']))[1], check['saved']) is True
        else:
            ok = st == 200 and got == want
        if ok: print(f'PASS {k}'); n['PASS'] += 1
        else: print(f'FAIL {k}: wrote {want!r} (HTTP {st}, {json.dumps(body)[:160]}), read back {got!r}'); n['FAIL'] += 1
        if not check: write(a.port, e, k, cur)
    print(f"\n{n['PASS']} pass, {n['FAIL']} fail, {n['SKIP']} skip")
    sys.exit(1 if n['FAIL'] else 0)


if __name__ == '__main__':
    main()
