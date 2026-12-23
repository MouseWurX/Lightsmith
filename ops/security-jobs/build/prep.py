import os
BASE=os.environ.get('SECURITY_JOBS_SCRATCH','/tmp/sec')   # downloads, trees and the kit
import sys,json,tarfile,shutil,os,re,glob,concurrent.futures as cf
sys.path.insert(0,BASE+'/kit')
from sandbox import Box
from pathlib import Path
P=Path(BASE+'/prep'); P.mkdir(exist_ok=True)
def istest(p): return bool(re.search(r'(^|/)(tests?|testing)/|(^|/)tests?[^/]*\.py$|_test\.py$|(^|/)conftest\.py$',p))
def unpack(f,to):
    t=tarfile.open(f)
    for m in t:
        if not m.isfile() or '/' not in m.name or m.size>3_000_000: continue
        p=m.name.split('/',1)[1]
        if '..' in p or p.startswith('/') or '\\' in p: continue
        q=to/p; q.parent.mkdir(parents=True,exist_ok=True); q.write_bytes(t.extractfile(m).read())
PT=['-m','pytest','-q','-p','no:cacheprovider','-p','no:faulthandler','-p','no:threadexception','-p','no:unraisableexception','--capture=sys','-rA','--tb=line','-o','addopts=','-o','filterwarnings=','--continue-on-collection-errors']
def res(o): return {m[2]:m[1] for m in re.finditer(r'^(PASSED|FAILED|ERROR) (\S+)',o,re.M)}
def one(d):
    c=json.load(open(d+'/meta.json')); g=c['ghsa'][5:]
    if c['lines']>520 or not c['tst']: return g,c,'skip',None,None,''
    R=P/g; shutil.rmtree(R,ignore_errors=True); unpack(d+'/vuln.tgz',R/'vuln'); unpack(d+'/fix.tgz',R/'fix')
    tst=[t for t in c['tst'] if re.search(r'(^|/)test[^/]*\.py$|_test\.py$|_tests\.py$',t)]
    # the fix's test files go into the vulnerable tree
    for t in {t for t in c['tst']}: 
        q=R/'vuln'/t; q.parent.mkdir(parents=True,exist_ok=True); shutil.copy(R/'fix'/t,q)
    path='/work/src:/work/lib:/work'
    b=Box(); out=[]
    for k in('vuln','fix'):
        code,o,s=b.run(R/k,PT+tst,seconds=45,path=path); (R/(k+'.txt')).write_text(o); out.append((code,res(o),round(s)))
    return g,c,'ran',out[0],out[1],''
if __name__=='__main__':
    ds=sorted(glob.glob(BASE+'/cand/*')); want=sys.argv[1:]
    if want: ds=[d for d in ds if any(w in d for w in want)]
    J={}
    with cf.ProcessPoolExecutor(3) as x:
        for g,c,s,a,b,_ in x.map(one,ds):
            if s=='skip': print(g,c['pkg'],'skip',c['lines'],flush=True); continue
            F=[t for t,v in b[1].items() if v=='PASSED' and a[1].get(t)!='PASSED']; K=[t for t,v in b[1].items() if v=='PASSED' and a[1].get(t)=='PASSED']
            J[g]=dict(F=F,K=K); print(g,c['pkg'],'vuln',a[0],a[2],'fix',b[0],b[2],'F',len(F),'K',len(K),'badfix',sum(v!='PASSED' for v in b[1].values()),flush=True)
    json.dump(J,open(BASE+'/prep/%s.json'%('all' if not want else '_'.join(want[:1])),'w'))
