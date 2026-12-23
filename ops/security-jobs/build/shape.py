import json,tarfile,io,re,difflib,os,glob
def pys(f):
    o={}
    for m in (t:=tarfile.open(f)):
        if m.isfile() and '/' in m.name and m.name.endswith('.py'): o[m.name.split('/',1)[1]]=t.extractfile(m).read().decode('utf8','replace').replace('\r\n','\n')
    return o
def istest(p): return bool(re.search(r'(^|/)(tests?|testing)/|(^|/)tests?[^/]*\.py$|_test\.py$|(^|/)conftest\.py$',p))
for d in sorted(glob.glob('cand/*')):
    c=json.load(open(d+'/meta.json')); A,B=pys(d+'/vuln.tgz'),pys(d+'/fix.tgz')
    src=[p for p in set(A)|set(B) if A.get(p)!=B.get(p) and not istest(p) and not re.match(r'(docs?|examples?|tasks|scripts|benchmarks|make)/|setup.py|noxfile',p)]
    tst=[p for p in B if istest(p) and A.get(p)!=B[p]]
    n=sum(1 for p in src for l in difflib.unified_diff(A.get(p,'').splitlines(),B.get(p,'').splitlines(),n=0) if l[:1] in '+-')
    c.update(src=src,tst=tst,lines=n); json.dump(c,open(d+'/meta.json','w'))
    print(d[10:],c['pkg'],c['prev'],n,len(src),src[:4],tst[:4])
