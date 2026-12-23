import tarfile,json,re
SKIP={'django/django','pallets/flask','psf/requests','sympy/sympy','sphinx-doc/sphinx','pytest-dev/pytest','scikit-learn/scikit-learn','matplotlib/matplotlib','astropy/astropy','pydata/xarray','mwaskom/seaborn','pylint-dev/pylint'}
out=[]
t=tarfile.open('adv.tgz','r|gz')
for m in t:
    if '/github-reviewed/' not in m.name or not m.name.endswith('.json'): continue
    d=json.load(t.extractfile(m))
    if d.get('withdrawn'): continue
    aff=[a for a in d.get('affected',[]) if a.get('package',{}).get('ecosystem')=='PyPI']
    if not aff: continue
    cs={re.match(r'https://github.com/([^/]+/[^/]+)/commit/([0-9a-f]{7,40})',r['url']) for r in d.get('references',[])}
    cs={(c[1],c[2]) for c in cs if c}
    if len(cs)!=1: continue
    r,s=cs.pop()
    if r.lower() in SKIP: continue
    fixed=[e['fixed'] for a in aff for g in a.get('ranges',[]) for e in g['events'] if 'fixed' in e]
    out.append(dict(ghsa=d['id'],cve=[a for a in d.get('aliases',[]) if a.startswith('CVE')],repo=r,sha=s,pkg=aff[0]['package']['name'],fixed=fixed,cwe=d.get('database_specific',{}).get('cwe_ids',[]),sev=d.get('database_specific',{}).get('severity'),summary=d.get('summary'),details=d.get('details')))
json.dump(out,open('cand.json','w'));print(len(out),len({o['repo'] for o in out}))
