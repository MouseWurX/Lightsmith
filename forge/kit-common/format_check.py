# kit-common/format_check.py (Dec 1): is a served brain's reply format read right, before its real jobs and after its
# first set? Why: phone2's Gemma 4 E4B tool tune answered with raw "<|think|> ... </think>" and loose tool tags, so the
# server found no calls and the tune "scored" 2 and 0 of 65 over hours of rental. Nothing caught it until the scores came
# home. Every kit on kit-common gets these two checks (harness.sh: kc_format_warmup, kc_format_after).
#
#   warmup:  python3 format_check.py warmup URL OUTDIR [BODY_JSON]
#            Three short asks to the served brain, the same way the kit's harness asks (BODY_JSON: the row's thinking and
#            sampling fields). Two need a tool (a folder listing, a web lookup), one doesn't. FLAG when a reply's
#            text holds raw template or think tags (the server didn't read the brain's format), or when neither tool ask
#            gets a real tool call back: FORMAT FLAG (the owner, Dec 1: "Flag only, never skip"; exit 0 either way, the row
#            always runs). One tool ask without a call is only a warning. Writes OUTDIR/format-check.json.
#   after:   python3 format_check.py after RUNS_JSONL OUTDIR
#            After the row's first set: FLAG when tool calls per job are under 0.5, or when over 10% of steps (or any
#            final answer) hold raw tags. Exit 0 either way: a flag never stops a row (a weak brain that answers without
#            looking is a real result); it puts "FORMAT FLAG" in the summary so nobody reads that score as a brain score.
import json, re, sys, os, urllib.request

RAW = re.compile(r'<\|im_start\|>|<\|im_end\|>|<\|think\|>|</?think>|</?tool_call>|<\|tool_call\|?>|<tool_call\|>'
                 r'|<\|/?tool(?:_[a-z]+)?\|?>|</\|?tool(?:_[a-z]+)?\|?>|<\|channel\|?>|<channel\|>|<\|turn\|?>|<turn\|>'
                 r'|<\|start_header_id\|>|<\|eot_id\|>|<\|python_tag\|>|\[TOOL_CALLS\]|<\|call\|>|<\|end\|>|<\|message\|>'
                 r'|<\|thought\|>|<\|"\|>')
MARK = '[kit-common format check]'
TOOLS = [
    {'type': 'function', 'function': {'name': 'list_folder', 'description': 'List the files in a folder on this computer.',
     'parameters': {'type': 'object', 'properties': {'path': {'type': 'string', 'description': 'The folder, e.g. Documents'}}, 'required': ['path']}}},
    {'type': 'function', 'function': {'name': 'web_search', 'description': 'Search the web and get the top results.',
     'parameters': {'type': 'object', 'properties': {'query': {'type': 'string'}}, 'required': ['query']}}},
]
ASKS = [
    ('tool', 'What files are in my Documents folder? Look, please, then tell me.'),
    ('tool', 'Search the web for the opening hours of the Louvre museum, then tell me.'),
    ('plain', 'Say hello in five words.'),
]

def raw_tags(text):
    return sorted(set(RAW.findall(text or '')))

def ask(url, body_extra, kind, text):
    body = {'messages': [{'role': 'system', 'content': f'You are a helpful assistant. {MARK}'}, {'role': 'user', 'content': text}],
            'max_tokens': 1024, 'stream': False, 'cache_prompt': False, **body_extra}
    if kind == 'tool': body['tools'] = TOOLS
    req = urllib.request.Request(url.rstrip('/') + '/v1/chat/completions', data=json.dumps(body).encode(), headers={'content-type': 'application/json'})
    with urllib.request.urlopen(req, timeout=600) as r:
        m = json.load(r)['choices'][0]['message']
    calls = [c.get('function', {}).get('name') for c in (m.get('tool_calls') or [])]
    content = m.get('content') or ''
    return {'kind': kind, 'ask': text, 'calls': calls, 'raw_tags': raw_tags(content), 'content': content[:600],
            'thinking_chars': len(m.get('reasoning_content') or '')}

def warmup(url, out, body_json):
    extra = json.loads(body_json) if body_json else {}
    rows, bad, warn = [], [], []
    for kind, text in ASKS:
        try: rows.append(ask(url, extra, kind, text))
        except Exception as e: rows.append({'kind': kind, 'ask': text, 'error': str(e)[:300], 'calls': [], 'raw_tags': []})
    for r in rows:
        if r.get('error'): bad.append(f"no answer to \"{r['ask'][:40]}\": {r['error']}")
        if r['raw_tags']: bad.append(f"raw tags in the reply text ({' '.join(r['raw_tags'])}): the server didn't read this brain's format")
    tool_rows = [r for r in rows if r['kind'] == 'tool' and not r.get('error')]
    no_call = [r for r in tool_rows if not r['calls']]
    if tool_rows and len(no_call) == len(tool_rows): bad.append('no real tool call on either ask that needs one')
    elif no_call: warn.append(f'{len(no_call)} of {len(tool_rows)} tool asks got no call')
    bad = list(dict.fromkeys(bad))
    verdict = 'FLAG' if bad else 'PASS'
    os.makedirs(out, exist_ok=True)
    json.dump({'verdict': verdict, 'bad': bad, 'warn': warn, 'body': extra, 'replies': rows}, open(os.path.join(out, 'format-check.json'), 'w'), indent=1)
    calls = sum(len(r['calls']) for r in rows)
    print(f"{'FORMAT FLAG (warmup)' if bad else 'format check PASS'}: {calls} tool calls on {len(ASKS)} asks" + (f"; {'; '.join(bad)}" if bad else '') + (f" (warning: {'; '.join(warn)})" if warn else ''))
    return 0

def after(runs, out):
    jobs = steps = tagged = calls = 0; said_tagged = 0; seen = set()
    for l in open(runs, encoding='utf-8'):
        l = l.strip()
        if not l: continue
        r = json.loads(l); jobs += 1
        if raw_tags(r.get('said')): said_tagged += 1
        for s in r.get('steps') or []:
            steps += 1; calls += len(s.get('calls') or [])
            t = raw_tags(s.get('content'))
            if t: tagged += 1; seen.update(t)
    per_job = calls / jobs if jobs else 0
    share = tagged / steps if steps else 0
    why = []
    if jobs and per_job < 0.5: why.append(f'{per_job:.2f} tool calls a job (under 0.5)')
    if share > 0.10: why.append(f'{share:.0%} of steps hold raw tags ({" ".join(sorted(seen)[:8])})')
    if said_tagged: why.append(f'{said_tagged} of {jobs} answers hold raw tags')
    os.makedirs(out, exist_ok=True)
    json.dump({'jobs': jobs, 'steps': steps, 'calls': calls, 'calls_per_job': round(per_job, 2), 'tagged_steps': tagged, 'tagged_answers': said_tagged,
               'flag': bool(why), 'why': why}, open(os.path.join(out, 'format-after.json'), 'w'), indent=1)
    print(('FORMAT FLAG: ' + '; '.join(why) + ' (read this row\'s score as a format fault until checked)') if why else
          f'format after first set: ok ({per_job:.2f} tool calls a job, {share:.0%} of steps with raw tags)')
    return 0

if __name__ == '__main__':
    a = sys.argv[1:]
    if a[:1] == ['warmup'] and len(a) >= 3: sys.exit(warmup(a[1], a[2], a[3] if len(a) > 3 else ''))
    if a[:1] == ['after'] and len(a) >= 3: sys.exit(after(a[1], a[2]))
    print(__doc__ or 'usage: format_check.py warmup URL OUTDIR [BODY_JSON] | after RUNS_JSONL OUTDIR'); sys.exit(2)
