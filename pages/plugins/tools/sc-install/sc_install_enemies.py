"""Write TACCO's enemies.jsonl from an sc_install_dump.py dump: ground enemies by faction (armour, weapons, roles),
the ships each faction's AI flies, and creatures with their variants. Read from record names, so it says what exists, not
how strong it is.

    python sc_install_enemies.py DUMP_B_FOLDER OUT_JSONL
"""
import gzip,json,re,sys,collections
DB=sys.argv[1].rstrip('/')+'/'; OUT=sys.argv[2]
meta=json.load(open(DB+'meta.json')); PATCH='.'.join(meta['version'].split('.')[:2])+'.0'; DATE=meta['date']
LIC="Read from the Star Citizen game files on the player's own install (record names); wording by Lightsmith"
FAC={'NineTails':'Nine Tails','NT':'Nine Tails','HH':'Headhunters','Headhunter':'Headhunters','CFP':'Citizens for Prosperity','Xenothreat':'XenoThreat','XT':'XenoThreat','CRIM':'criminals (generic)','Criminal':'criminals (generic)','PIR':'pirates (Arena Commander)','SEC':'security forces','UEE':'UEE Navy','CIV':'civilians','Vanduul':'Vanduul','Salamanders':'Salamanders','Moraine':'Moraine','Rayari':'Rayari','PeoplesAlliance':"People's Alliance",'Aciedo':'Aciedo','Ruto':'Ruto','DeadSaints':'Dead Saints','BitZeros':'Bit Zeros','Frontier':'Frontier Fighters','IK':'criminals (Ivan Krol)','HOS':'hostile','Kel-To':'Kel-To','Hurston':'Hurston Security','Crusader':'Crusader Security','BlacJac':'BlacJac Security','Microtech':'microTech Security','ArcCorp':'ArcCorp Security','Eckhart':'Eckhart Security','Shubin':'Shubin security'}
def fac_of(parts):
    for p in reversed(parts):
        if p in FAC: return FAC[p]
    return None
# ground combatants
G=collections.defaultdict(lambda:{'w':set(),'arm':set(),'elite':False,'roles':set(),'law':set()})
for l in gzip.open(DB+'actor-actors.jsonl.gz','rt'):
    n=json.loads(l)['name'].split('.',1)[1]
    if n.startswith('V2_Combatant_'):
        p=n.split('_')[2:]
        law=p[0] if p else ''; arm=p[1] if len(p)>1 else ''; wpn=p[2] if len(p)>2 else ''
        f=fac_of(p) or ('lawful forces' if law=='Lawful' else 'criminals (generic)')
        g=G[f]; g['law'].add(law.lower()); g['arm'].add(arm.lower()); g['w'].add(re.sub(r'(?<=[a-z])(?=[A-Z])',' ',wpn).lower()); g['elite']|=('Elite' in p)
    elif re.match(r'PU_Human[-_]',n) and re.search(r'Grunt|Guard|Enemy|Security|Sniper|Heavy|Soldier',n):
        p=re.split(r'[-_]',n)
        f=fac_of(p) or next((FAC.get(x) for x in p if FAC.get(x)),None) or ('contested-zone defenders' if 'Contestedzones' in n else None)
        if not f: continue
        g=G[f]
        for r in ('Grunt','Guard','Sniper','Security','Heavy','Light','Medium','Elite','Captain','Boss'):
            if r in p or r.lower() in n.lower(): g['roles'].add(r.lower())
out=[]
for f,g in sorted(G.items()):
    s=[f'{f[0].upper()+f[1:]} on foot ({PATCH} game files).']
    a=sorted(x for x in g['arm'] if x in ('light','medium','heavy'))
    if a: s.append('Armour: '+', '.join(a)+'.')
    WN={'pistol':'pistol','rifle':'rifle','smg':'SMG','shotgun':'shotgun','lmg':'LMG','sniper':'sniper rifle','glauncher':'grenade launcher'}
    w=sorted({WN[x] for x in g['w'] if x in WN})
    if w: s.append('Weapons: '+', '.join(w)+'.')
    r=sorted(g['roles']-{'light','medium','heavy'})
    if r: s.append('Roles: '+', '.join(r)+'.')
    if g['elite']: s.append('Has elite variants.')
    if g['law']: s.append('Side: '+', '.join(sorted(g['law']))+'.')
    out.append({'id':'enemy-ground-'+re.sub(r'[^a-z0-9]+','-',f.lower()).strip('-'),'topic':'enemies','title':f'{f} ground enemies','text':' '.join(s),'patch':PATCH,'source':f'Star Citizen game files (patch {PATCH}), actor records','date':DATE,'licence':LIC})
# enemy ships by faction
S=collections.defaultdict(set); EL=collections.defaultdict(set)
MK={'AEGS':'Aegis','ANVL':'Anvil','DRAK':'Drake','MISC':'MISC','RSI':'RSI','CRUS':'Crusader','ORIG':'Origin','ESPR':'Esperia','KRIG':'Kruger','GLSN':'Gatac','XNAA':'Aopoa','VNCL':'Vanduul','MRAI':'Mirai','ARGO':'Argo','CNOU':'C.O.','BANU':'Banu','TMBL':'Tumbril','GAMA':'Gatac'}
for l in gzip.open(DB+'entities-spaceships.jsonl.gz','rt'):
    n=json.loads(l)['name'].split('.',1)[1]
    m=re.match(r'([A-Z]{4})_(.+?)_(?:PU|EA)_AI_(.+)$',n)
    if not m: continue
    mk,ship,rest=m.groups(); p=rest.split('_')
    f=fac_of(p)
    if not f or f=='civilians': continue
    nm=f"{MK.get(mk,mk)} {ship.replace('_',' ')}"
    S[f].add(nm)
    if 'Elite' in p or 'Super' in p: EL[f].add(nm)
for f,ships in sorted(S.items()):
    s=[f'{f[0].upper()+f[1:]} fly these ships in {PATCH}: '+', '.join(sorted(ships))+'.']
    if EL[f]: s.append('Elite versions: '+', '.join(sorted(EL[f]))+'.')
    out.append({'id':'enemy-ships-'+re.sub(r'[^a-z0-9]+','-',f.lower()).strip('-'),'topic':'enemies','title':f'{f} ships','text':' '.join(s)[:1190],'patch':PATCH,'source':f'Star Citizen game files (patch {PATCH}), ship records','date':DATE,'licence':LIC})
# creatures
CR=collections.defaultdict(set)
for l in gzip.open(DB+'actor-actors.jsonl.gz','rt'):
    n=json.loads(l)['name'].split('.',1)[1]
    for c in ('Kopion','Quasigrazer','Tauroch','Valakkar','Marok','Stormwal','Vindel','Yormandi','Aloprat'):
        if n.lower().startswith(c.lower()) or n.lower().startswith('character.'+c.lower()):
            CR[c].add(re.sub(r'^'+c+'_?','',n,flags=re.I).replace('_',' ').strip() or 'standard')
for l in gzip.open(DB+'character.jsonl.gz','rt'):
    n=json.loads(l)['name'].split('.',1)[1]
    for c in ('Valakkar','Kopion','Marok','Quasigrazer','Tauroch','Yormandi'):
        if n.lower().startswith(c.lower()): CR[c].add(re.sub(r'^'+c+'_?','',n,flags=re.I).replace('_',' ').strip() or 'standard')
for c,v in sorted(CR.items()):
    v=sorted(x for x in v if x)
    out.append({'id':'creature-'+c.lower(),'topic':'enemies','title':f'{c} (creature)','text':f'The {c} is a creature in Star Citizen {PATCH}. Variants in the game files: '+', '.join(v[:15])+'.','patch':PATCH,'source':f'Star Citizen game files (patch {PATCH}), actor records','date':DATE,'licence':LIC})
open(OUT,'w').write(''.join(json.dumps(o,ensure_ascii=False)+'\n' for o in out)); print(len(out),'enemy facts')
