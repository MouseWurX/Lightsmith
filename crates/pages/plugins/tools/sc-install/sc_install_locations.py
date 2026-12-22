"""Write TACCO's locations.jsonl from an sc_install_dump.py dump: every named star-map place (planets, moons, stations,
landing zones, outposts, points of interest) with where it sits, its services, respawn and jurisdiction.

    python sc_install_locations.py DUMP_FOLDER OUT_JSONL
"""
import gzip,json,re,sys,collections
D=sys.argv[1].rstrip('/')+'/'; OUT=sys.argv[2]
loc={}
for line in gzip.open(D+'global.ini.gz','rt',encoding='utf-8-sig',errors='replace'):
    if '=' in line:
        k,v=line.split('=',1); loc[k.strip().split(',')[0].casefold()]=v.strip()
def L(k):
    if not isinstance(k,str) or not k.startswith('@'): return None
    v=loc.get(k[1:].casefold()); return v if v and v.strip() and not v.startswith('@') and 'PLACEHOLDER' not in v else None
meta=json.load(open(D+'meta.json')); PATCH='.'.join(meta['version'].split('.')[:2])+'.0'; DATE=meta['date']
rows=[json.loads(l) for l in gzip.open(D+'starmap.jsonl.gz','rt')]
types={x['name']:(L(x['data'].get('name')) or x['data'].get('name') or '') for x in rows if x['type']=='StarMapObjectType'}
am={}
for l in gzip.open(D+'starmapamenitytypes.jsonl.gz','rt'):
    x=json.loads(l); d=x.get('data') or {}; am[x['name']]=L(d.get('displayName')) or d.get('name')
objs={x['name']:x for x in rows if x['type']=='StarMapObject'}
fac={}
for l in gzip.open(D+'factions.jsonl.gz','rt'):
    x=json.loads(l); d=x.get('data') or {}; fac[x['name']]=L(d.get('displayName')) or L(d.get('name')) or x['name'].split('.',1)[1]
def nm(ref):
    o=objs.get(ref); return L((o or {}).get('data',{}).get('name')) if o else None
TN={'pointofinterest':'point of interest','manmade':'structure','landingzone':'landing zone','spacestation':'space station','jumppoint':'jump point','lagrangepoint':'Lagrange point','asteroidfield':'asteroid field','asteroidbelt':'asteroid belt'}
def tp(o):
    t=types.get((o['data'].get('type') or {}).get('__ref'),'')
    t=t if t and not t.startswith('@') else (o['data'].get('navIcon') or '')
    t=t.split('_')[0]
    return TN.get(t.lower().replace(' ',''),re.sub(r'(?<=[a-z])(?=[A-Z])',' ',t))
def chain(o):
    out=[]; seen=set(); p=(o['data'].get('parent') or {}).get('__ref')
    while p and p in objs and p not in seen:
        seen.add(p); n=nm(p); 
        if n: out.append((n,tp(objs[p])))
        p=(objs[p]['data'].get('parent') or {}).get('__ref')
    return out
out=[]; seen=collections.Counter(); skipped=0
for ref,o in objs.items():
    d=o['data']; n=L(d.get('name'))
    if not n or d.get('hideInStarmap'): skipped+=1; continue
    t=tp(o).strip(); ch=chain(o)
    s=[f'{n} is a{"n" if t[:1].lower() in "aeiou" else ""} {t.lower() or "location"}'+(' in '+', '.join(f'{a} ({b.lower()})' if b else a for a,b in ch) if ch else '')+'.']
    sysname=next((a for a,b in reversed(ch) if 'system' in b.lower() or 'star' in b.lower()),None)
    if sysname: s.append(f'System: {sysname}.')
    if ch: s.append(f'Parent: {ch[0][0]}.')
    a=[am.get(x.get('__ref') if isinstance(x,dict) else x) for x in d.get('amenities') or []]
    a=[x for x in a if x]
    if a: s.append('Services: '+', '.join(sorted(set(a)))+'.')
    if d.get('respawnLocationType') not in (None,'None','Other'): s.append(f"Respawn: {re.sub(r'(?<=[a-z])(?=[A-Z])',' ',d['respawnLocationType']).lower()}.")
    j=(d.get('jurisdiction') or {}).get('__ref') if isinstance(d.get('jurisdiction'),dict) else None
    if j: s.append(f"Jurisdiction: {re.sub(r'(?<=[a-z])(?=[A-Z])',' ',j.split('.',1)[1].replace('_',' '))}.")
    q=(d.get('quantumTravelData') or {}).get('arrivalRadius')
    if q: s.append(f'Quantum arrival distance: {q/1000:g} km.')
    if d.get('blockTravel'): s.append('Quantum travel blocked.')
    base=re.sub(r'[^a-z0-9]+','-',(n+' '+(ch[0][0] if ch else '')).lower()).strip('-')[:70]; seen[base]+=1
    out.append({'id':'place-'+base+(f'-{seen[base]}' if seen[base]>1 else ''),'topic':'locations','title':n+(f' ({ch[0][0]})' if ch else ''),'text':' '.join(s)[:1190],'patch':PATCH,'source':f'Star Citizen game files (patch {PATCH}), star map','date':DATE,'licence':"Read from the Star Citizen game files on the player's own install; wording by Lightsmith"})
open(OUT,'w').write(''.join(json.dumps(o,ensure_ascii=False)+'\n' for o in out))
print(len(out),'places;',skipped,'skipped')
