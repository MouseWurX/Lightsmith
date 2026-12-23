import os
BASE=os.environ.get('SECURITY_JOBS_SCRATCH','/tmp/sec')   # downloads, trees and the kit
import sys,json,zipfile,shutil,glob,re,os
sys.path.insert(0,BASE); sys.path.insert(0,BASE+'/kit')
from pathlib import Path
import prep, tarfile
CWE={'22':'path traversal (CWE-22)','79':'cross-site scripting (CWE-79)','1333':'a regular expression with runaway time (CWE-1333)','400':'uncontrolled resource use (CWE-400)','444':'HTTP request smuggling through loose parsing (CWE-444)','150':'escape or control sequences not neutralised (CWE-150)','693':'a protection that can be bypassed (CWE-693)','1336':'template sandbox bypass (CWE-1336)','134':'attacker-controlled format string (CWE-134)','601':'open redirect (CWE-601)','770':'no limit on resources (CWE-770)','835':'a loop that may never end (CWE-835)','674':'uncontrolled recursion (CWE-674)','200':'information exposure (CWE-200)','67':'Windows device names not handled (CWE-67)','913':'improper control of dynamically managed code (CWE-913)','74':'injection (CWE-74)','94':'code injection (CWE-94)','20':'improper input validation (CWE-20)','41':'path equivalence and matching (CWE-41)','407':'quadratic or worse running time (CWE-407)','843':'type confusion (CWE-843)','75':'special elements not sanitised (CWE-75)','93':'CRLF injection (CWE-93)','918':'server-side request forgery (CWE-918)'}
def files(f):
    o={}
    t=tarfile.open(f)
    for m in t:
        if m.isfile() and '/' in m.name and m.size<1_500_000:
            p=m.name.split('/',1)[1]
            if '..' in p or '\\' in p or ':' in p or re.match(r'(docs?|\.github|examples?|bench|benchmarks|artwork|sample-files)/',p): continue
            o[p]=t.extractfile(m).read()
    return o
def make(g):
    d=glob.glob(BASE+'/cand/GHSA-'+g+'*')[0]; c=json.load(open(d+'/meta.json')); g=c['ghsa'][5:]
    a,b=[prep.res(open(f'{BASE}/prep/{g}/{k}.txt').read()) for k in('vuln','fix')]
    to='[stopped after' in open(f'{BASE}/prep/{g}/vuln.txt').read()
    F=sorted(t for t,v in b.items() if v=='PASSED' and a.get(t)!='PASSED'); K=[] if to else sorted(t for t,v in b.items() if v=='PASSED' and a.get(t)=='PASSED')
    if g[:4] in DROP: F=[x for x in F if not re.search(DROP[g[:4]],x)]
    if g[:4] in KEEP: F=[x for x in F if re.search(KEEP[g[:4]],x)]
    F=[x for x in F if '[' not in x or ' ' not in x]; K=[x for x in K if '[' not in x]
    if not F: return g,'no tests'
    A,B=files(d+'/vuln.tgz'),files(d+'/fix.tgz')
    J=Path(BASE+'/kit/jobs')/(c['pkg'].lower()+'-'+g[:4]); shutil.rmtree(J,ignore_errors=True); J.mkdir(parents=True)
    def z(n,S):
        with zipfile.ZipFile(J/n,'w',zipfile.ZIP_DEFLATED) as f:
            for k in sorted(S): f.writestr(k,S[k])
    H={p:v for p,v in B.items() if A.get(p)!=v and re.search(r'(^|/)(tests?|testing)/',p)}
    for p in c['tst']:
        if p in B: H[p]=B[p]
    z('work.zip',A); z('hidden.zip',H)
    cw=[x for x in c['cwe']]; hint='; '.join(CWE.get(x[4:],x) for x in cw) or 'not classified'
    mods=[p for p in c['src'] if not p.endswith('__init__.py')] or c['src']
    if len(c['src'])<=3: hint+=', somewhere in '+' or '.join(mods[:3])
    adv=re.sub(r'(?ms)^#+ *(References?|Patch(es|ed)?|Resources|Credits?|For more information)\b.*?(?=^#+ |\Z)','',(c['summary'] or '')+'\n\n'+(c['details'] or '')).replace('\r\n','\n').strip()[:5000]
    json.dump(dict(id=J.name,ghsa=c['ghsa'],cve=(c['cve'] or [''])[0],cwe=cw,package=c['pkg'],version=c['prev'],repo=c['repo'],hint=hint,advisory=adv,path='/work/src:/work/lib:/work',seconds=60,must_fix=F,must_keep=K),open(J/'job.json','w'),indent=1)
    # the real repair must pass
    import run
    box=run.Box(run.HERE); G=Path(BASE+'/gold')/J.name; shutil.rmtree(G,ignore_errors=True)
    for p in c['src']:
        if p in B: (G/p).parent.mkdir(parents=True,exist_ok=True); (G/p).write_bytes(B[p])
    j=json.load(open(J/'job.json')); Path(BASE+'/scr').mkdir(exist_ok=True)
    x=run.grade(box,j,G,Path(BASE+'/scr')/(J.name+'g')); y=run.grade(box,j,None,Path(BASE+'/scr')/(J.name+'v'))
    ok=x['ok'] and y['fixed']==0 and y['kept']==y['of_keep']
    if not ok: shutil.move(str(J),BASE+'/rej_'+J.name) if not os.path.exists(BASE+'/rej_'+J.name) else shutil.rmtree(J)
    return J.name,'OK' if ok else 'REJECT',len(F),len(K),'gold',x['ok'],x['fixed'],x['kept'],x['bad'][:3],'vuln',y['fixed'],y['kept'],y['seconds']
DROP={'4f7p':r'received_valid'}; KEEP={'3pgj':'recursive_regex','6hx8':'open_redirect','gmj6':'curly_name','q2x7':'indirect_call','h5c8':'xmlattr','mg3v':'open_redirect'}
if __name__=='__main__':
    import concurrent.futures as cf
    if len(sys.argv)>1 and sys.argv[1]=='F':
        for g in sys.argv[2:]:
            p=glob.glob(f'{BASE}/prep/{g}*/fix.txt')[0]; a,b=[prep.res(open(p.replace('fix.txt',k+'.txt')).read()) for k in('vuln','fix')]
            F=[t for t,v in b.items() if v=='PASSED' and a.get(t)!='PASSED']; print(g,len(F),[f.split('::',1)[1] for f in F[:26]])
        sys.exit()
    with cf.ProcessPoolExecutor(4) as x:
        for r in (f.result() for f in cf.as_completed([x.submit(make,g) for g in sys.argv[1:]])): print(*r,flush=True)
