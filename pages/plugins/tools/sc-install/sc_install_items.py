"""Write TACCO's items.jsonl: item stats from an sc_install_dump.py dump of the current game, matched by name and type to
the Star Citizen Wiki API item list (sc-items.json, saved from the browser), which adds UEX shop prices and, for
weapons, the wiki's damage numbers, each labelled with its own patch. Items the game files lack keep the wiki's values,
and say so.

    python sc_install_items.py DUMP_FOLDER SC_ITEMS_JSON OUT_JSONL
"""
import gzip,json,re,sys,collections
D=sys.argv[1].rstrip('/')+'/'; WIKI=sys.argv[2]; OUT=sys.argv[3]
loc={}
for line in gzip.open(D+'global.ini.gz','rt',encoding='utf-8-sig',errors='replace'):
    if '=' in line:
        k,v=line.split('=',1); loc[k.strip().split(',')[0].casefold()]=v.strip()
def L(k):
    if not isinstance(k,str) or not k.startswith('@'): return None
    v=loc.get(k[1:].casefold()); return v if v and v.strip() and not v.startswith('@') else None
meta=json.load(open(D+'meta.json')); PATCH='.'.join(meta['version'].split('.')[:2])+'.0'; DATE=meta['date']
TYPES={'Shield','PowerPlant','Cooler','QuantumDrive','JumpDrive','Radar','WeaponGun','Missile','EMP','QuantumInterdictionGenerator','WeaponMining','MiningModifier','SalvageHead','TractorBeam','WeaponPersonal','Gadget','Armor'}
def num(v):
    if isinstance(v,float):
        v=round(v,2); 
        if v==int(v): v=int(v)
    return f'{v:,}' if isinstance(v,(int,float)) else str(v)
def deltas(c):
    out={}
    for st in c.get('states') or []:
        if not st or st.get('name')!='Online': continue
        for d in st.get('deltas') or []:
            if not d: continue
            for kind in ('generation','consumption'):
                a=d.get(kind)
                if a:
                    r=a.get('resourceAmountPerSecond') or {}
                    v=r.get('units',r.get('standardResourceUnits'))
                    if v is not None: out[(kind,a.get('resource'))]=v
    return out
five={}
for l in gzip.open(D+'entities-scitem.jsonl.gz','rt'):
    x=json.loads(l); d=x.get('data') or {}
    if '/templates/' in x['file'] or re.search(r'(_test|_template|_ai_|_npc)',x['name'],re.I): continue
    cs={c['__type']:c for c in d.get('Components') or [] if c}
    a=(cs.get('SAttachableComponentParams') or {}).get('AttachDef') or {}
    t=a.get('Type')
    if t not in TYPES: continue
    name=L((a.get('Localization') or {}).get('Name'))
    if not name or 'PLACEHOLDER' in name: continue
    st=[]
    h=(cs.get('SHealthComponentParams') or {}).get('Health')
    sh=cs.get('SCItemShieldGeneratorParams')
    if sh:
        st+= [('Shield max health',sh.get('MaxShieldHealth')),('Shield regen per second',sh.get('MaxShieldRegen')),('Regen delay after damage (s)',sh.get('DamagedRegenDelay')),('Regen delay after going down (s)',sh.get('DownedRegenDelay'))]
    qd=(cs.get('SCItemQuantumDriveParams') or {}).get('params')
    if qd:
        sp=qd.get('driveSpeed'); st+=[('Quantum speed (km/s)',round(sp/1000) if sp else None),('Cooldown (s)',qd.get('cooldownTime'))]
        spool=(cs.get('SCItemQuantumDriveParams') or {}).get('params',{}).get('spoolUpTime')
        if spool is not None: st.append(('Spool time (s)',spool))
        f=(cs.get('SCItemQuantumDriveParams') or {}).get('quantumFuelRequirement')
        if f is not None: st.append(('Quantum fuel use',f))
    dl=deltas(cs.get('ItemResourceComponentParams') or {})
    for (k,r),v in sorted(dl.items()):
        if k=='generation' and r in ('Power','Coolant'): st.append((f'{r} output',v))
        if k=='consumption' and r=='Power': st.append(('Power draw',v))
    di=(cs.get('SDistortionParams') or {}).get('Maximum')
    if h: st.append(('Health',h))
    if di and di<500000: st.append(('Distortion limit',di))
    five.setdefault((name.casefold(),t),{'n':name,'t':t,'s':a.get('Size'),'g':a.get('Grade'),'stats':[(k,v) for k,v in st if v is not None]})
rows=json.load(open(WIKI))
WT={'FPS Weapon':'WeaponPersonal','E M P':'EMP'}
for r in rows: r['t']=WT.get(r['t'],r['t'].replace(' ',''))
GR={1:'A',2:'B',3:'C',4:'D'}
def price_txt(b):
    if not b: return 'Shops: none listed.'
    return 'Buy price: '+'; '.join(f'{num(p)} aUEC at {t} ({", ".join(dict.fromkeys(x for x in (l,par,sy) if x))}), reported {dt}' for p,t,l,par,sy,dt,ver in b[:6])+' (UEX, reported in patch 4.10.3).'
LIC='Numbers from the Star Citizen game files on the player\'s own install (patch '+PATCH+') and the Star Citizen Wiki API (4.10.3); prices reported to UEX (uexcorp.space), via the wiki API; wording by Lightsmith'
out=[]; seen=collections.Counter(); used=set(); n5=0
def slug(s): return re.sub(r'[^a-z0-9]+','-',s.lower()).strip('-')[:60]
for r in rows:
    k=(r['n'].casefold(),r['t']); f=five.get(k)
    maker=r.get('m'); seen[r['n']]+=1
    kind=re.sub(r'(?<=[a-z])(?=[A-Z])',' ',r['t']).lower()
    if f:
        used.add(k); n5+=1
        g=GR.get(f['g'],f['g'])
        t=[f"The {r['n']} is a size {f['s']} grade {g} {kind}"+(f' made by {maker}' if maker else '')+'.', f"Size: {f['s']}. Grade: {g}."]
        t+= [f'{lab}: {num(v)}.' for lab,v in f['stats']]
        if r['t'] in ('WeaponGun','WeaponPersonal','Missile','WeaponMining','MiningModifier','SalvageHead','TractorBeam','Gadget','EMP','QuantumInterdictionGenerator') and r.get('stats'):
            t.append('From the wiki at patch 4.10.3: '+' '.join(f"{re.sub(r'^(vehicle weapon|personal weapon|weapon) ','',p.replace('_',' ')).capitalize()}: {num(v)}." for p,v in r['stats'][:10]))
        patch=PATCH; src='Star Citizen game files (patch '+PATCH+'); https://api.star-citizen.wiki'
    else:
        t=[f"The {r['n']} is a size {r.get('s')} grade {r.get('g') or '?'} {(r.get('c') or '').lower()} {kind}".replace('  ',' ')+(f' made by {maker}' if maker else '')+'. (Not found in the 5.0 game files by name; these are the wiki\'s 4.10.3 values.)']
        t+= [f"{p.replace('_',' ').capitalize()}: {num(v)}." for p,v in (r.get('stats') or [])[:12]]
        patch='4.10.3'; src='https://api.star-citizen.wiki'
    if r.get('craft'): t.append('Craftable: yes.')
    t.append(price_txt(r.get('buy')))
    out.append({'id':'item-'+slug(r['n']+' '+(maker or ''))+(f'-{seen[r["n"]]}' if seen[r['n']]>1 else ''),'topic':'items','title':f"{r['n']} ({maker})" if maker else r['n'],'text':re.sub(r'\.\.(?=\s|$)','.',' '.join(t))[:1190],'patch':patch,'source':src,'date':DATE,'licence':LIC})
# items new in 5.0 (not in the wiki list)
new=0
for k,f in sorted(five.items()):
    if k in used: continue
    new+=1; g=GR.get(f['g'],f['g']); kind=re.sub(r'(?<=[a-z])(?=[A-Z])',' ',f['t']).lower()
    t=[f"The {f['n']} is a size {f['s']} grade {g} {kind}. New in, or renamed for, patch {PATCH} (not in the wiki's 4.10.3 list).",f"Size: {f['s']}. Grade: {g}."]+[f'{lab}: {num(v)}.' for lab,v in f['stats']]
    seen[f['n']]+=1
    out.append({'id':'item-'+slug(f['n'])+(f'-{seen[f["n"]]}' if seen[f['n']]>1 else ''),'topic':'items','title':f['n'],'text':' '.join(t)[:1190],'patch':PATCH,'source':'Star Citizen game files (patch '+PATCH+')','date':DATE,'licence':LIC})
open(OUT,'w').write(''.join(json.dumps(o,ensure_ascii=False)+'\n' for o in out))
print(len(rows),'wiki rows;',n5,'matched in',PATCH,';',new,'only in',PATCH,';',len(out),'facts')
