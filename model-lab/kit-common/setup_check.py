# kit-common/setup_check.py (Dec 1): a brain must be served as what it is. Why: Gemma rows ran as family "qwen" (thinking
# asked on every step, Qwen's sampling) in heretic-ab, phone2 and more before anyone caught it; the owner: "you did the gemma
# setup bug multiple times". Two hard checks, both abort (exit 1), never just warn:
#
#   rows (free, before any rental; kc_prelaunch runs it, and the pod runs kc_prelaunch first):
#       stdin: TSV lines "name repo file flags family"; each row's brain kind comes from its repo and file names.
#       - a row's family must be one the harness has for that kind (gpt-oss rows as gpt-oss, deepseek as deepseek);
#       - a brain that isn't recognisably Qwen run under family qwen (which asks for Qwen thinking and sampling) must
#         say its thinking with ENV:BOB_ROW_THINK=on|off; a Gemma brain must have BOB_ROW_THINK=off and
#         BOB_ROW_SAMPLING=gemma4 (the tested Gemma setup) unless the row says ENV:KC_SETUP=own with a reason in its note;
#       - a name the table can't place at all must say its thinking the same way.
#   serve (after a row's server starts, before its jobs): python3 setup_check.py serve URL GGUF NAME REPO FILE FLAGS FAMILY BODY_JSON OUT
#       - reads the served file's general.architecture (GGUF header) and the server's chat template (/props), and checks
#         both against the row's kind (a Gemma row must serve a gemma* file with a Gemma template, and so on);
#       - renders one turn with the row's own thinking fields (/apply-template) and checks the thinking switch did what the
#         row says: Gemma 4 with thinking off must have no <|think|>, with it on must have it; Qwen 3 with thinking off must
#         carry the empty <think></think> block (or no thinking opener) and with it on must not.
#       Writes OUT/setup-check.json. MOCK: the mock's /props says what to expect (mock_rules.py MOCK_ARCH).
import json, os, re, sys, urllib.request

# brain kind from its names, most specific first
KINDS = [
    ('gemma4', r'gemma[-_ ]?4'), ('gemma', r'gemma'), ('gpt-oss', r'gpt[-_ ]?oss'), ('deepseek', r'deepseek'),
    ('qwen', r'qwen|qwq|bonsai|inkling|saluki|ista\b|raon|enfield|ouro|looped'),
    ('other', r'phi[-_ ]?\d|smollm|lfm|granite|mistral|ministral|devstral|glm|hermes|llama|nemotron|olmo|falcon|exaone|kimi|minimax'),
]
HARNESS_FAMILY = {'gpt-oss': 'gpt-oss', 'deepseek': 'deepseek'}  # kinds with their own harness family; the rest run as qwen

def kind_of(repo, file):
    hay = f'{repo} {file}'.lower()
    for k, pat in KINDS:
        if re.search(pat, hay): return k
    return 'unknown'

def row_env(flags):
    return dict(t[4:].split('=', 1) for t in flags.split() if t.startswith('ENV:') and '=' in t)

def check_row(name, repo, file, flags, family, note=''):
    k, env, bad = kind_of(repo, file), row_env(flags), []
    fam = (family or 'qwen').strip()
    want = HARNESS_FAMILY.get(k)
    if want and fam != want: bad.append(f'{name}: a {k} brain must run as family {want}, the row says {fam}')
    if fam in HARNESS_FAMILY.values() and k not in (fam, 'unknown'): bad.append(f'{name}: family {fam} on a {k} brain')
    think = env.get('BOB_ROW_THINK')
    if think is not None and think not in ('on', 'off'): bad.append(f'{name}: BOB_ROW_THINK={think} (use on or off)')
    if fam == 'qwen' and k not in ('qwen',):
        if k.startswith('gemma'):
            if env.get('KC_SETUP') == 'own':
                if not note.strip(): bad.append(f'{name}: KC_SETUP=own needs the reason in the row note')
            elif think != 'off' or env.get('BOB_ROW_SAMPLING') != 'gemma4':
                bad.append(f'{name}: a Gemma brain under family qwen needs ENV:BOB_ROW_THINK=off ENV:BOB_ROW_SAMPLING=gemma4 '
                           f'(the phone2/heretic-ab bug: Qwen thinking and sampling on Gemma)')
        elif think is None:
            bad.append(f'{name}: a {k} brain under family qwen gets Qwen thinking unless the row says ENV:BOB_ROW_THINK=on or off')
    return k, bad

def rows_main():
    bad, seen = [], []
    for l in sys.stdin:
        if not l.strip(): continue
        name, repo, file, flags, family, note = (l.rstrip('\n').split('\t') + [''] * 6)[:6]
        k, b = check_row(name, repo, file, flags, family, note)
        seen.append(f'{name}={k}'); bad += b
    if bad:
        print('SETUP CHECK REFUSED (a brain would not be served as what it is):'); [print('  ' + x) for x in bad]; return 1
    print(f'setup check OK: {len(seen)} rows, each served as its own kind')
    return 0

def http(url, body=None):
    req = urllib.request.Request(url, data=json.dumps(body).encode() if body is not None else None, headers={'content-type': 'application/json'})
    with urllib.request.urlopen(req, timeout=120) as r: return json.load(r)

def gguf_arch(path, ggufpy):
    try:
        sys.path.insert(0, ggufpy); import gguf
        f = gguf.GGUFReader(path).fields.get('general.architecture')
        return bytes(f.parts[-1]).decode() if f else ''
    except Exception as e:
        return f'unreadable ({str(e)[:80]})'

def serve_main(url, path, ggufpy, name, repo, file, flags, family, body_json, out):
    k, bad = check_row(name, repo, file, flags, family)
    body = json.loads(body_json) if body_json else {}
    props = http(url.rstrip('/') + '/props')
    tmpl = props.get('chat_template') or ''
    mock_arch = props.get('mock_arch')
    arch = mock_arch if mock_arch is not None else gguf_arch(path, ggufpy)
    if k.startswith('gemma'):
        if not arch.startswith('gemma'): bad.append(f'{name}: a Gemma row serves a file whose architecture is {arch!r}')
        if '<|turn>' not in tmpl and '<start_of_turn>' not in tmpl: bad.append(f'{name}: a Gemma row is served with a template that is not Gemma\'s')
    elif arch and not arch.startswith('unreadable'):
        ak = kind_of(arch.replace('gptoss', 'gpt-oss'), '')
        # a file of a kind with its own setup (Gemma, GPT-OSS, DeepSeek) served under another kind's row
        if ak in ('gemma4', 'gemma', 'gpt-oss', 'deepseek') and not (ak.startswith('gemma') and k.startswith('gemma')) and ak != k:
            bad.append(f'{name}: a {k} row serves a file whose architecture is {arch!r}')
    rendered, think_ask = '', None
    kw = body.get('chat_template_kwargs') or {}
    if 'enable_thinking' in kw: think_ask = bool(kw['enable_thinking'])
    try:
        rendered = http(url.rstrip('/') + '/apply-template', {'messages': [{'role': 'user', 'content': 'hello'}], **body}).get('prompt', '')
    except Exception as e:
        bad.append(f'{name}: the server would not render a turn (/apply-template): {str(e)[:120]}')
    if rendered and think_ask is not None:
        if (k.startswith('gemma') or arch.startswith('gemma')):
            has = '<|think|>' in rendered
            if has != think_ask: bad.append(f'{name}: thinking asked {"on" if think_ask else "off"}, but the Gemma prompt {"has" if has else "lacks"} <|think|>')
        elif k == 'qwen' and '<think>' in tmpl:
            empty = bool(re.search(r'<think>\s*</think>\s*$', rendered))
            if think_ask and empty: bad.append(f'{name}: thinking asked on, but the Qwen prompt closes thinking (empty <think></think>)')
            if not think_ask and not empty and rendered.rstrip().endswith('<think>'): bad.append(f'{name}: thinking asked off, but the Qwen prompt opens thinking')
    rec = {'name': name, 'kind': k, 'family': family, 'arch': arch, 'template_head': tmpl[:200], 'thinking_asked': think_ask,
           'rendered_tail': rendered[-300:], 'body': body, 'bad': bad}
    os.makedirs(out, exist_ok=True); json.dump(rec, open(os.path.join(out, 'setup-check.json'), 'w'), indent=1)
    if bad:
        print('SETUP CHECK FAILED: ' + '; '.join(bad)); return 1
    print(f'setup check OK: {k} brain, file architecture {arch or "?"}, thinking {"on" if think_ask else "off" if think_ask is False else "as the template defaults"} and the prompt agrees')
    return 0

if __name__ == '__main__':
    a = sys.argv[1:]
    if a[:1] == ['rows']: sys.exit(rows_main())
    if a[:1] == ['kind'] and len(a) >= 3: print(kind_of(a[1], a[2])); sys.exit(0)
    if a[:1] == ['serve'] and len(a) >= 11: sys.exit(serve_main(*a[1:11]))
    print('usage: setup_check.py rows < TSV | serve URL GGUF GGUFPY NAME REPO FILE FLAGS FAMILY BODY_JSON OUT'); sys.exit(2)
