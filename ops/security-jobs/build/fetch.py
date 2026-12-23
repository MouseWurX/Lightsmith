# Fetches a hand-picked list of public package sources (the release before each fix, and the fix commit), one at a time.
import json,re,urllib.request,os,time,sys
from packaging.version import Version as V
P='''h5c8 h75v gmj6 q2x7 cpwx h4m5 vqfr jjg7 v973 v92g 2h4p jr9p 428g 58cw 98gj 9f5j 3wwr vp47 89v8 xc3p 7rxf qhx9 c33w 8v8h 847f 3pgj 9w8r 5239 4vvm vr63 m449 2q4j 9mvc f2v5 x7hp 9m86 g867 59g5 wp53 gmj9 5rfv hp3v ffg3 xjw2 wqc8 xrx6 p5w8 2m57 27jp xmww v5gw f96h 4ppp m5ff 73m2 4f7p mg3v 6hx8 px8h xg9f hgf8 29vq jfmj 78cv 5rjg wqvq gm62 m9mq'''.split()
W='jinja2 babel h11 idna mako markdown2 marshmallow mistune ecdsa asteval flask-cors bottle configobj hpack h2 oauthlib pygments pypdf python-multipart restrictedpython rsa sqlparse starlette waitress webob werkzeug zipp tornado setuptools urllib3 bleach'.split()
def get(u):
    b=urllib.request.urlopen(urllib.request.Request(u,headers={'User-Agent':'python-fetch/1.0'}),timeout=40).read(40_000_000); time.sleep(.3); return b
vers={}
for c in json.load(open('cand.json')):
    k=c['ghsa'].split('-')[1]
    if k not in P or c['pkg'].lower() not in W: continue
    d='cand/'+c['ghsa']
    if os.path.exists(d): continue
    try:
        p=c['pkg'].lower()
        if p not in vers: vers[p]=json.loads(get(f'https://pypi.org/pypi/{p}/json'))
        vs=sorted(V(v) for v in vers[p]['releases'] if re.fullmatch(r'[\d.]+',v))
        prev=max([v for f in c['fixed'] for v in [max([x for x in vs if x<V(f)],default=V('0'))]])
        a=None
        names=[str(prev)]
        raw=[v for v in vers[p]['releases'] if re.fullmatch(r'[\d.]+',v) and V(v)==prev][0]
        for t in dict.fromkeys(['v'+raw,raw,'rel_'+raw.replace('.','_'),f'version-{raw}','r'+raw]):
            try: a=get(f"https://codeload.github.com/{c['repo']}/tar.gz/refs/tags/{t}"); break
            except urllib.error.HTTPError as e:
                if e.code not in(404,): raise
        if not a: print(c['ghsa'],p,raw,'no tag'); continue
        b=get(f"https://codeload.github.com/{c['repo']}/tar.gz/{c['sha']}")
        os.makedirs(d); open(d+'/vuln.tgz','wb').write(a); open(d+'/fix.tgz','wb').write(b); c['prev']=raw; json.dump(c,open(d+'/meta.json','w'))
        print(c['ghsa'],p,raw,'ok',flush=True)
    except Exception as e: print(c['ghsa'],p,'ERR',repr(e)[:100],flush=True)
