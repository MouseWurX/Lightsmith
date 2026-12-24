import json,sys,os
import sys
B = (os.environ.get('BENCH_FACTS_DIR') or sys.argv[1]).rstrip('/') + '/'
SRC='Checked by Claude from the reference solution of SWE-bench Verified task %s (task text under each project\'s own licence; SWE-bench is MIT)'
def write(batch,rows,bench='swe-bench-verified'):
    out=[]
    for (item,thing,prop,val,scope,path,ans) in rows:
        assert len(val)<=180,(len(val),val)
        r=dict(thing=thing,property=prop,value=val,unit='',scope=scope,quality=1.0,
               pack='lw-benchmark-answers' if ans else 'lw-computing-facts',
               piece=f'{bench}-{item}',source=SRC%item,path=path)
        assert len(json.dumps(r,ensure_ascii=False))<=900,len(json.dumps(r))
        out.append(r)
    open(f'{B}{bench}/facts/{batch}.jsonl','w').write(''.join(json.dumps(r,ensure_ascii=False)+'\n' for r in out))
    p=B+'RECHECK.md'; L=open(p).read().split('\n')
    row=f'| {bench} | {batch} | yes | {len(out)} | - | - | - | {len(out)} |'
    L=[l for l in L if not l.startswith(f'| {bench} | {batch} |')]
    last=max(i for i,l in enumerate(L) if l.startswith('|')); L.insert(last+1,row)
    open(p,'w').write('\n'.join(L)); print(row)
