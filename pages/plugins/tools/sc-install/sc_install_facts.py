"""Write TACCO's crafting.jsonl and missions.jsonl from an sc_install_dump.py dump (blueprints, parts, quality
effects, which missions hand them out; missions with systems, hauling asks, reputation and blueprint rewards).

    python sc_install_facts.py CRAFTING_OUT MISSIONS_OUT [DUMP_FOLDER]   (default dump folder: dump/ beside this file)

Reads the dump only; never the game folder. Every fact carries the game version from dump/meta.json.
"""
import collections
import gzip
import json
import re
import sys
from pathlib import Path

D = str(Path(sys.argv[3]) if len(sys.argv) > 3 else Path(__file__).resolve().parent / 'dump') + '/'


def index():
    """English names (global.ini) and, for every item record, its name, type, size, grade and maker."""
    loc = {}
    for line in gzip.open(D + 'global.ini.gz', 'rt', encoding='utf-8-sig', errors='replace'):
        if '=' in line:
            k, v = line.split('=', 1)
            loc[k.strip().split(',')[0].casefold()] = v.strip()
    mf = {}
    for l in gzip.open(D + 'scitemmanufacturer.jsonl.gz', 'rt'):
        x = json.loads(l); d = x.get('data') or {}
        lo = d.get('Localization') or {}
        n = lo.get('Name') if isinstance(lo, dict) else None
        mf[x['name']] = (loc.get(n[1:].casefold()) if n and n.startswith('@') else n) or d.get('Code')
    idx = {}
    for l in gzip.open(D + 'entities-scitem.jsonl.gz', 'rt'):
        x = json.loads(l); d = x.get('data') or {}
        for c in d.get('Components') or []:
            if c and c.get('__type') == 'SAttachableComponentParams':
                a = c.get('AttachDef') or {}; lz = a.get('Localization') or {}
                n = lz.get('Name') or ''
                m = (a.get('Manufacturer') or {}).get('__ref')
                idx[x['name']] = {'n': loc.get(n[1:].casefold()) if n.startswith('@') else None, 't': a.get('Type'),
                                  'st': a.get('SubType'), 's': a.get('Size'), 'g': a.get('Grade'), 'm': mf.get(m)}
                break
    return loc, idx


loc, idx = index()
meta = json.load(open(D + 'meta.json'))
PATCH = '.'.join(meta['version'].split('.')[:2]) + '.0'
DATE=meta['date']; SRC=f'Star Citizen {PATCH} game files (Data.p4k, read on the player\'s computer)'
LIC='Numbers read from the Star Citizen game files on the player\'s own install; wording by Lightsmith'
def L(k):
    if not isinstance(k,str) or not k: return None
    if not k.startswith('@'): return k
    v=loc.get(k[1:].casefold()); return v if v and not v.startswith('@') and v.strip() else None
def rd(path): return [json.loads(l) for l in gzip.open(D+path,'rt')]
SM={x['name']:x for x in rd('starmap.jsonl.gz') if x['type']=='StarMapObject'}
def place(ref):
    """A star-map place's name with its parent, e.g. 'Lorville (Hurston)'; systems as 'the Pyro system'."""
    o=SM.get(ref)
    if not o: return None
    n=L(o['data'].get('name'))
    if not n: return None
    if re.search(r'(Star|SolarSystem)$',ref): return f'anywhere in {n.replace(" Star","").replace(" system","")}'
    p=SM.get((o['data'].get('parent') or {}).get('__ref') or '')
    pn=L(p['data'].get('name')) if p else None
    return f'{n} ({pn})' if pn and not re.search(r'(Star|SolarSystem)$',p['name']) else n
def offered(c,g):
    out=[]
    pre=list(c.get('additionalPrerequisites') or [])+list(((c.get('availability') or {}).get('prerequisites')) or [])+list(((g.get('defaultAvailability') or {}).get('prerequisites')) or [])
    for p in pre:
        if p and p.get('__type')=='ContractPrerequisite_Location':
            v=place((p.get('locationAvailable') or {}).get('__ref'))
            if v: out.append(v)
    return out
LCLASS={'ClusterHub':'a settlement hub','LEOStation':'a space station in low orbit','SpaceLocation':'a site in space','Location':'a surface or space site'}
def where_kind(c):
    k=set()
    for m in re.findall(r'MissionLocationClass\.([A-Za-z]+)',json.dumps(c.get('paramOverrides') or {})): k.add(LCLASS.get(m,re.sub(r'(?<=[a-z])(?=[A-Z])',' ',m).lower()))
    return sorted(k)
res={}
for x in rd('resourcetypedatabase.jsonl.gz'):
    res[x['name']]=L((x.get('data') or {}).get('displayName')) or x['name'].split('.',1)[1]
def iname(ref):
    v=idx.get(ref) or {}; return v.get('n') or ref.split('.',1)[-1]
props={}; pools={}
craft=rd('crafting.jsonl.gz')
for x in craft:
    d=x.get('data') or {}
    if x['type']=='CraftingGameplayPropertyDef': props[x['name']]=L(d.get('propertyName')) or x['name'].split('GPP_')[-1].replace('_',' ')
    if x['type']=='BlueprintPoolRecord': pools[x['name']]=[r['blueprintRecord']['__ref'] for r in d.get('blueprintRewards') or [] if r.get('blueprintRecord')]
def num(v):
    s=f'{v:.3f}'.rstrip('0').rstrip('.'); return s
def leaf(o):
    t=o.get('__type')
    if t=='CraftingCost_Resource':
        q=(o.get('quantity') or {}); scu=q.get('standardCargoUnits')
        if scu is None and 'centiSCU' in q: scu=q['centiSCU']/100
        if scu is None and 'microSCU' in q: scu=q['microSCU']/1e6
        r=res.get((o.get('resource') or {}).get('__ref'),'?')
        s=f'{num(scu)} SCU of {r}' if scu is not None else r
    elif t=='CraftingCost_Item':
        s=f"{o.get('quantity',1)} x {iname((o.get('entityClass') or {}).get('__ref',''))}"
    else:
        return None
    if (o.get('minQuality') or 0)>1: s+=f' (quality {o["minQuality"]} or better)'
    return s
def mods(o,acc):
    for c in o.get('context') or []:
        if c and c.get('__type')=='CraftingCostContext_ResultGameplayPropertyModifiers':
            for m in [m for m in ((c.get('gameplayPropertyModifiers') or {}).get('gameplayPropertyModifiers') or []) if m]:
                p=props.get((m.get('gameplayPropertyRecord') or {}).get('__ref'))
                vr=(m.get('valueRanges') or [{}])[0] or {}
                a,b=vr.get('modifierAtStart'),vr.get('modifierAtEnd')
                if p and a is not None and b is not None: acc[p]=(a,b)
def slot_text(o,acc):
    mods(o,acc)
    t=o.get('__type')
    if t!='CraftingCost_Select': return leaf(o)
    opts=[slot_text(c,acc) for c in o.get('options') or [] if c]
    opts=[s for s in opts if s]
    if not opts: return None
    n=o.get('count',1)
    return (' or '.join(opts) if n==1 and len(opts)>1 else '; '.join(opts))
by_ref={}
for x in craft:
    if x['type']!='CraftingBlueprintRecord': continue
    bp=(x.get('data') or {}).get('blueprint') or {}
    ps=bp.get('processSpecificData') or {}
    if ps.get('__type')!='CraftingProcess_Creation': continue
    out=(ps.get('entityClass') or {}).get('__ref'); 
    if not out: continue
    it=idx.get(out) or {}
    name=it.get('n') or out.split('.',1)[1]
    tier=(bp.get('tiers') or [{}])[0]; costs=((tier.get('recipe') or {}).get('costs') or {})
    ct=costs.get('craftTime') or {}
    secs=ct.get('days',0)*86400+ct.get('hours',0)*3600+ct.get('minutes',0)*60+(ct.get('seconds') or 0)
    acc={}; slots=[]
    mc=costs.get('mandatoryCost') or {}
    for s in (mc.get('options') or []) if mc.get('__type')=='CraftingCost_Select' else [mc]:
        if not s: continue
        txt=slot_text(s,acc)
        nm=L(((s.get('nameInfo') or {}).get('displayName'))) or ((s.get('nameInfo') or {}).get('debugName') or '').title()
        if txt: slots.append((nm,txt))
    opt=[slot_text(s,acc) for s in costs.get('optionalCosts') or [] if s]
    by_ref[x['name']]=dict(name=name,item=it,secs=secs,slots=slots,opt=[o for o in opt if o],mods=acc,cat=((bp.get('category') or {}).get('__ref') or '').split('.')[-1])
# contracts that hand out blueprint pools
pool_by={}  # blueprint ref -> set of contract labels
contracts=[]
for x in rd('contracts.jsonl.gz'):
    if x['type']!='ContractGenerator': continue
    for g in (x.get('data') or {}).get('generators') or []:
        if g.get('notForRelease') or g.get('workInProgress'): continue
        for key in ('introContracts','contracts'):
            for c in g.get(key) or []:
                if not c or c.get('notForRelease') or c.get('workInProgress'): continue
                contracts.append((x['name'],g,c))
def strp(c,name):
    for p in ((c.get('paramOverrides') or {}).get('stringParamOverrides') or []):
        if p.get('param')==name: return L(p.get('value'))
def systems(c):
    s=[]
    for p in ((c.get('paramOverrides') or {}).get('propertyOverrides') or []):
        if p.get('extendedTextToken')=='System':
            for o in ((p.get('value') or {}).get('options') or []):
                v=L(o.get('textId')); 
                if v: s.append(v)
    return s
def giver(xname,g,c):
    v=strp(c,'Contractor') or strp(g.get('contractParams') or {},'Contractor') or xname.split('.',1)[1].split('_')[0]
    return v if ' ' in v else re.sub(r'(?<=[a-z])(?=[A-Z])',' ',v)
for xname,g,c in contracts:
    t=strp(c,'Title') or strp(g.get('contractParams') or {},'Title')
    if not t: continue
    t=re.sub(r'~mission\(([^)|]*)[^)]*\)',lambda m:'['+m.group(1).lower()+']',t)
    at=offered(c,g)
    lab=f'"{t}" ({giver(xname,g,c)}'+(', offered '+(' or '.join(sorted(set(at))) if at[0].startswith('anywhere') else 'at '+' or '.join(sorted(set(at))))+')' if at else ')')
    for r in ((c.get('contractResults') or {}).get('contractResults') or []):
        p=(r.get('blueprintPool') or {}).get('__ref') if isinstance(r.get('blueprintPool'),dict) else None
        for b in pools.get(p,[]): pool_by.setdefault(b,set()).add(lab)
KIND={'WeaponGun':'ship gun','WeaponPersonal':'personal weapon','WeaponAttachment':'weapon attachment','WeaponMining':'mining laser','MiningModifier':'mining module','PowerPlant':'power plant','QuantumDrive':'quantum drive','Radar':'radar','Cooler':'cooler','Shield':'shield','Gadget':'mining gadget','SalvageModifier':'salvage module','DockingCollar':'docking collar','Char_Armor_Torso':'armour core','Char_Armor_Arms':'armour arms','Char_Armor_Legs':'armour legs','Char_Armor_Helmet':'helmet','Char_Armor_Undersuit':'undersuit','Char_Armor_Backpack':'backpack','Cargo':'cargo container','Misc':'item'}
SUB={'Light':'light','Medium':'medium','Heavy':'heavy','Small':'small','Magazine':'magazine','IronSight':'sight','Barrel':'barrel','Utility':'utility','Fuel':'fuel'}
def kind_of(it):
    t=it.get('t') or 'item'; k=KIND.get(t) or re.sub(r'(?<=[a-z])(?=[A-Z])',' ',t).replace('_',' ').lower()
    sub=SUB.get(it.get('st') or '')
    if sub=='magazine' or sub=='sight' or sub=='barrel': k=sub
    elif sub: k=sub+' '+k
    s=it.get('s')
    return (f'size {s} ' if s and t not in ('Char_Armor_Torso','Char_Armor_Arms','Char_Armor_Legs','Char_Armor_Helmet','Char_Armor_Undersuit') else '')+k
out=[]; seen=collections.Counter()
def tm(s):
    s=int(round(s)); h,m,sec=s//3600,(s%3600)//60,s%60
    return ' '.join(p for p in [f'{h} h' if h else '',f'{m} min' if m else '',f'{sec} s' if sec else ''] if p) or '0 s'
for ref,b in sorted(by_ref.items(),key=lambda kv:kv[1]['name']):
    it=b['item']; seen[b['name']]+=1
    kind=kind_of(it)
    t=[f"The {b['name']} blueprint crafts a{'n' if kind[:1] in 'aeiou' else ''} {kind}"+(f" made by {it['m']}" if it.get('m') else '')+'.']
    t.append(f"Craft time: {tm(b['secs'])}.")
    if b['slots']: t.append('Parts: '+'; '.join(f'{n}: {s}' for n,s in b['slots'])+'.')
    if b['opt']: t.append('Optional: '+'; '.join(b['opt'])+'.')
    if b['mods']: t.append('Material quality changes: '+'; '.join(f'{p} x{num(a)} to x{num(c)}' for p,(a,c) in sorted(b['mods'].items()))+' (from lowest to highest quality).')
    ms=sorted(pool_by.get(ref,[]))
    if ms: t.append('Won from missions: '+'; '.join(ms[:6])+(f'; and {len(ms)-6} more' if len(ms)>6 else '')+'.')
    i='bp-'+re.sub(r'[^a-z0-9]+','-',b['name'].lower()).strip('-')[:60]+(f'-{seen[b["name"]]}' if seen[b['name']]>1 else '')
    out.append({'id':i,'topic':'crafting','title':f"{b['name']} blueprint",'text':re.sub(r'\.\.(?=\s|$)','.',' '.join(t))[:1190],'patch':PATCH,'source':SRC,'date':DATE,'licence':LIC})
open(sys.argv[1],'w').write(''.join(json.dumps(o,ensure_ascii=False)+'\n' for o in out))
print(len(out),'blueprints;',sum(1 for r in by_ref if r in pool_by),'with missions;',len(contracts),'contracts')

# ---- missions (contracts) ----
bpname={r:b['name'] for r,b in by_ref.items()}
def facname(ref):
    return re.sub(r'(?<=[a-z])(?=[A-Z])',' ',(ref or '').split('.',1)[-1].replace('FactionReputation_','').replace('Lawful_','').replace('Guild_','').replace('_',' ')).strip()
M={}
for xname,g,c in contracts:
    t=strp(c,'Title') or strp(g.get('contractParams') or {},'Title')
    if not t: continue
    t=re.sub(r'~mission\(([^)|]*)[^)]*\)',lambda m:'['+m.group(1).lower()+']',t)
    gv=giver(xname,g,c); key=(t,gv)
    m=M.setdefault(key,{'at':set(),'kind':set(),'sys':set(),'bp':set(),'haul':set(),'rep':set(),'tmpl':set(),'once':False,'players':set(),'board':set()})
    m['sys'].update(systems(c)); m['at'].update(offered(c,g)); m['kind'].update(where_kind(c))
    tp=((c.get('template') or {}).get('__ref') or '').split('.',1)[-1]
    if tp: m['tmpl'].add(tp)
    av=c.get('availability') or g.get('defaultAvailability') or {}
    if av.get('onceOnly'): m['once']=True
    if av.get('maxPlayersPerInstance'): m['players'].add(av['maxPlayersPerInstance'])
    for p in ((c.get('paramOverrides') or {}).get('propertyOverrides') or []):
        for h in ((p.get('value') or {}).get('haulingOrderContent') or []):
            if h and h.get('resource'):
                r=res.get(h['resource'].get('__ref'),'?'); a,b=h.get('minSCU'),h.get('maxSCU')
                m['haul'].add(f'{r} ({num(a)} SCU)' if a==b else f'{r} ({num(a)} to {num(b)} SCU)')
    for r in ((c.get('contractResults') or {}).get('contractResults') or []):
        bpp=r.get('blueprintPool')
        if isinstance(bpp,dict):
            for b in pools.get(bpp.get('__ref'),[]):
                if b in bpname: m['bp'].add(bpname[b])
        rep=(r.get('contractResultReputationAmounts') or {}).get('factionReputation')
        if isinstance(rep,dict): m['rep'].add(facname(rep.get('__ref')))
TYPE=[('resourcegathering','resource gathering'),('salvage','salvage'),('bounty','bounty hunting'),('assassin','bounty hunting'),('delivery','delivery'),('hauling','hauling'),('cargo','hauling'),('mining','mining'),('defend','defence'),('patrol','patrol'),('recover','recovery'),('investigat','investigation'),('escort','escort'),('destroy','destruction'),('eliminat','combat'),('kill','combat'),('rescue','rescue'),('repair','repair'),('race','racing'),('hack','hacking'),('steal','theft'),('smuggl','smuggling')]
mo=[]; seen2=collections.Counter()
for (t,gv),m in sorted(M.items()):
    tl=' '.join(m['tmpl']).lower(); kinds=sorted({v for k,v in TYPE if k in tl})
    s=[f'"{t}" is a mission from {gv}.']
    if kinds: s.append('Type: '+', '.join(kinds)+'.')
    if m['sys']: s.append('Systems: '+', '.join(sorted(m['sys']))+'.')
    if m['at']:
        a=sorted(m['at']); s.append('Offered: '+'; '.join(x if x.startswith('anywhere') else 'at '+x for x in a[:8])+(f'; and {len(a)-8} more places' if len(a)>8 else '')+'.')
    if m['kind']: s.append('Takes place at: '+' or '.join(sorted(m['kind']))+'.')
    if m['haul']: s.append('Asks for: '+'; '.join(sorted(m['haul']))+'.')
    if m['rep']: s.append('Reputation with: '+', '.join(sorted(m['rep']))+'.')
    if m['players']: s.append('Players per instance: '+', '.join(str(p) for p in sorted(m['players']))+'.')
    if m['once']: s.append('Once only: yes.')
    if m['bp']:
        b=sorted(m['bp']); s.append('Blueprint rewards (one chosen from the pool): '+'; '.join(b[:12])+(f'; and {len(b)-12} more' if len(b)>12 else '')+'.')
    s.append('Pay is worked out by the game when the mission is offered.')
    base=re.sub(r'[^a-z0-9]+','-',(t+' '+gv).lower()).strip('-')[:70]; seen2[base]+=1
    mo.append({'id':'mission-'+base+(f'-{seen2[base]}' if seen2[base]>1 else ''),'topic':'missions','title':f'{t} ({gv})','text':re.sub(r'\.\.(?=\s|$)','.',' '.join(s))[:1190],'patch':PATCH,'source':SRC,'date':DATE,'licence':LIC})
open(sys.argv[2],'w').write(''.join(json.dumps(o,ensure_ascii=False)+'\n' for o in mo))
print(len(mo),'missions')
