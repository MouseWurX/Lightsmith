"""UEX helpers for TACCO facts (terminals, item prices) and, run directly, trade.jsonl from uex_prices.py output.

    python uex5.py UEX_FOLDER OUT_JSONL
"""
"""Shared helpers: UEX terminals and prices (for items.jsonl) and commodities.jsonl."""
import gzip,json,time,re,sys,collections
U=sys.argv[1].rstrip('/')+'/'
def rd(n): return json.load(gzip.open(U+n+'.json.gz','rt'))['data']
TERM={}
for t in rd('terminals'):
    where=', '.join(dict.fromkeys(x for x in (t.get('city_name') or t.get('space_station_name') or t.get('outpost_name'), t.get('moon_name'), t.get('planet_name'), t.get('star_system_name')) if x))
    n=t.get('displayname') or t.get('name')
    where=', '.join(x for x in where.split(', ') if x and x!=n)
    TERM[t['id']]=(n, where, t.get('star_system_name'))
def day(ts): return time.strftime('%Y-%m-%d',time.gmtime(ts))
def num(v): return f'{v:,}' if isinstance(v,int) else f'{v:,.2f}'.rstrip('0').rstrip('.')
def item_prices():
    by=collections.defaultdict(list)
    for p in rd('items_prices_all'):
        if p.get('price_buy'): by[(p.get('item_name') or '').casefold()].append(p)
    return by
def price_text(ps):
    ps=sorted(ps,key=lambda p:(p['price_buy'],-p['date_modified']))[:6]
    parts=[]
    for p in ps:
        n,w,_=TERM.get(p['id_terminal'],(p.get('terminal_name'),'',''))
        parts.append(f"{num(p['price_buy'])} aUEC at {n}"+(f' ({w})' if w and w!=n else '')+f", reported {day(p['date_modified'])}")
    return 'Buy price: '+'; '.join(parts)+' (reported to UEX).'
if __name__=='__main__':
    OUT=sys.argv[2]; PATCH=json.load(open(U+'meta.json')).get('live') or '5.0.0'; DATE=json.load(open(U+'meta.json'))['date']
    by=collections.defaultdict(list)
    for p in rd('commodities_prices_all'): by[p['commodity_name']].append(p)
    out=[]
    for name,ps in sorted(by.items()):
        buy=sorted([p for p in ps if p.get('price_buy')],key=lambda p:p['price_buy'])[:5]
        sell=sorted([p for p in ps if p.get('price_sell')],key=lambda p:-p['price_sell'])[:5]
        def line(p,k):
            n,w,_=TERM.get(p['id_terminal'],(p.get('terminal_name'),'',''))
            return f"{num(p[k])} aUEC per SCU at {n}"+(f' ({w})' if w and w!=n else '')+f", reported {day(p['date_modified'])}"
        s=[f'{name} is a trade commodity.']
        if buy: s.append('Cheapest to buy: '+'; '.join(line(p,'price_buy') for p in buy)+'.')
        if sell: s.append('Best to sell: '+'; '.join(line(p,'price_sell') for p in sell)+'.')
        if not buy and not sell: continue
        s.append(f'Bought at {sum(1 for p in ps if p.get("price_buy"))} terminals and sold at {sum(1 for p in ps if p.get("price_sell"))}. Prices are reported to UEX by players and change with stock.')
        out.append({'id':'trade-'+re.sub(r'[^a-z0-9]+','-',name.lower()).strip('-'),'topic':'trade','title':f'{name} (commodity prices)','text':' '.join(s)[:1190],'patch':PATCH,'source':'https://uexcorp.space (UEX API 2.0)','date':DATE,'licence':'Prices reported to UEX (uexcorp.space) by players; wording by Lightsmith'})
    open(OUT,'w').write(''.join(json.dumps(o,ensure_ascii=False)+'\n' for o in out)); print(len(out),'commodities')
