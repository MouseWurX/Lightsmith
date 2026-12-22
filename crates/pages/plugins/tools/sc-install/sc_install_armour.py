"""Write TACCO's armour.jsonl from sc_install_dump.py dumps: every named personal armour piece with its weight class, damage
reduction, temperature range, radiation capacity, storage and (with UEX_FOLDER) UEX shop prices.

    python sc_install_armour.py DUMP_FOLDER DUMP_B_FOLDER OUT_JSONL [UEX_FOLDER]
"""
import gzip,json,re,sys,collections,os
D=sys.argv[1].rstrip('/')+'/'; DB=sys.argv[2].rstrip('/')+'/'; OUT=sys.argv[3]; UEXDIR=sys.argv[4] if len(sys.argv)>4 else None
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
UP={}
if UEXDIR:
    _a=sys.argv; sys.argv=[_a[0],UEXDIR]; import uex5 as UX; sys.argv=_a; UP=UX.item_prices()
loc={}
for line in gzip.open(D+'global.ini.gz','rt',encoding='utf-8-sig',errors='replace'):
    if '=' in line:
        k,v=line.split('=',1); loc[k.strip().split(',')[0].casefold()]=v.strip()
def L(k):
    if not isinstance(k,str) or not k.startswith('@'): return None
    v=loc.get(k[1:].casefold()); return v if v and v.strip() and not v.startswith('@') and 'PLACEHOLDER' not in v else None
meta=json.load(open(D+'meta.json')); PATCH='.'.join(meta['version'].split('.')[:2])+'.0'; DATE=meta['date']
mf={}
for l in gzip.open(D+'scitemmanufacturer.jsonl.gz','rt'):
    x=json.loads(l); d=x.get('data') or {}; lo=d.get('Localization') or {}
    mf[x['name']]=L(lo.get('Name')) if isinstance(lo,dict) else None
DMG={}
for l in gzip.open(DB+'damage.jsonl.gz','rt'):
    x=json.loads(l); DMG[x['name']]=((x.get('data') or {}).get('damageResistance')) or {}
INV={}
for l in gzip.open(DB+'inventorycontainers.jsonl.gz','rt'):
    x=json.loads(l); cap=(((x.get('data') or {}).get('inventoryType') or {}).get('capacity') or {})
    v=cap.get('microSCU'); v=v/1e6 if v is not None else (cap.get('centiSCU',0)/100 if 'centiSCU' in cap else cap.get('standardCargoUnits'))
    if v: INV[x['name']]=v
PART={'Char_Armor_Torso':'core','Char_Armor_Arms':'arms','Char_Armor_Legs':'legs','Char_Armor_Helmet':'helmet','Char_Armor_Undersuit':'undersuit','Char_Armor_Backpack':'backpack'}
out=[]; seen=collections.Counter(); done=set()
for l in gzip.open(D+'entities-scitem.jsonl.gz','rt'):
    x=json.loads(l)
    if '/templates/' in x['file'] or re.search(r'(_test|_template|_npc|_ai_)',x['name'],re.I): continue
    cs={c['__type']:c for c in (x.get('data') or {}).get('Components') or [] if c}
    a=(cs.get('SAttachableComponentParams') or {}).get('AttachDef') or {}
    t=a.get('Type')
    if t not in PART: continue
    n=L((a.get('Localization') or {}).get('Name'))
    if not n: continue
    wc=(a.get('SubType') or '').lower(); wc='' if wc in ('undefined','personal') else wc
    m=mf.get((a.get('Manufacturer') or {}).get('__ref'))
    s=[f"The {n} is {'a ' if not wc else ('an ' if wc[0] in 'aeiou' else 'a ')}{(wc+' ') if wc else ''}armour {PART[t]}"+(f' made by {m}' if m else '')+'.']
    arm=cs.get('SCItemSuitArmorParams') or {}
    dr=DMG.get((arm.get('damageResistance') or {}).get('__ref') or '')
    if dr:
        parts=[]
        for k in ('Physical','Energy','Distortion','Thermal','Biochemical','Stun'):
            e=dr.get(k+'Resistance') or {}
            mu=e.get('Multiplier')
            if mu is not None and mu<1: parts.append(f'{k.lower()} {round((1-mu)*100)}%')
        if parts: s.append('Damage reduction: '+', '.join(parts)+'.')
    cl=cs.get('SCItemClothingParams') or {}
    tr=cl.get('TemperatureResistance') or {}
    if tr.get('MinResistance') is not None: s.append(f"Temperature range: {tr['MinResistance']:g} to {tr.get('MaxResistance'):g} C.")
    rr=cl.get('RadiationResistance') or {}
    if rr.get('MaximumRadiationCapacity'): s.append(f"Radiation capacity: {rr['MaximumRadiationCapacity']:,.0f}, cleared at {rr.get('RadiationDissipationRate',0):g} a second.")
    inv=INV.get(((cs.get('SCItemInventoryContainerComponentParams') or {}).get('containerParams') or {}).get('__ref') or '')
    if inv: s.append(f'Storage: {inv*1e6:,.0f} microSCU ({inv:g} SCU).')
    up=UP.get(n.casefold())
    if up: s.append(UX.price_text(up))
    key=(n,' '.join(s))
    if key in done: continue
    done.add(key); seen[n]+=1
    out.append({'id':'armour-'+re.sub(r'[^a-z0-9]+','-',n.lower()).strip('-')[:60]+(f'-{seen[n]}' if seen[n]>1 else ''),'topic':'armour','title':n+(f' ({m})' if m else ''),'text':' '.join(s)[:1190],'patch':PATCH,'source':f'Star Citizen game files (patch {PATCH})'+('; https://uexcorp.space' if up else ''),'date':DATE,'licence':"Read from the Star Citizen game files on the player's own install; prices reported to UEX (uexcorp.space); wording by Lightsmith"})
out=[o for o in out if not o['id'].endswith(tuple(f'-{i}' for i in range(2,99))) or True]
open(OUT,'w').write(''.join(json.dumps(o,ensure_ascii=False)+'\n' for o in out)); print(len(out),'armour pieces')
