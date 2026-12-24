# Builds Lightwell packs from the checked benchmark facts: one pack per subject plus the answers pack.
import json, glob, os, sys, time, collections
B = sys.argv[1].rstrip('/') + '/'   # folder holding <benchmark>/facts/*.jsonl
OUT = sys.argv[2].rstrip('/') + '/'  # where the packs are written
NAME={'lw-benchmark-answers':'Benchmark answers','lw-mathematics-facts':'Mathematics facts',
 'lw-computing-facts':'Computing facts','lw-biology-facts':'Biology facts','lw-chemistry-facts':'Chemistry facts',
 'lw-physics-facts':'Physics facts','lw-medicine-facts':'Medicine facts','lw-humanities-facts':'Humanities facts',
 'lw-engineering-facts':'Engineering facts','lw-general-facts':'General facts','lw-geography-facts':'Geography facts',
 'lw-sociology-facts':'Sociology facts','lw-astronomy-facts':'Astronomy facts','lw-history-facts':'History facts'}
LIC=('Facts written by Claude from the public benchmark sources. HLE is MIT; Terminal-Bench is Apache 2.0; '
     'SWE-bench is MIT and each task text keeps its own project licence.')
SRC='HLE-Verified (arXiv 2602.13964), Terminal-Bench 1 and 2, SWE-bench Verified'
rows=collections.defaultdict(dict); order=collections.defaultdict(list); drop=0
for d in ('hle-verified','terminal-bench','terminal-bench-2','swe-bench-verified'):
    for f in sorted(glob.glob(B+d+'/facts/*.jsonl')):
        for l in open(f, encoding='utf-8'):
            if not l.strip(): continue
            r=json.loads(l); p=r.pop('pack')
            k=(r['thing'].lower(), r['property'].lower(), r.get('scope','').lower())
            if k in rows[p]: drop+=1; continue
            rows[p][k]=r; order[p].append(k)
built=time.strftime('%Y-%m-%d')
for p, rs in sorted(rows.items()):
    d=OUT+p; os.makedirs(d, exist_ok=True)
    with open(d+'/facts.jsonl','w',encoding='utf-8',newline='\n') as w:
        for k in order[p]: w.write(json.dumps(rs[k], ensure_ascii=False)+'\n')
    meta=dict(id=p, name=NAME[p], kind='reference', licence=LIC, source=SRC, facts=len(rs), built=built)
    json.dump(meta, open(d+'/pack.json','w',encoding='utf-8',newline='\n'), indent=2, ensure_ascii=False)
    print(f'{p}: {len(rs)} facts')
print('duplicates merged away:', drop)
