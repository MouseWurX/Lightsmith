# Shared strict rules for every kit's mock server (kit-common, Nov 30). The fold bug got through because the mocks took
# anything. MOCK_SERVE picks which real server the mock behaves like:
#   vllm       no /props (404, as vLLM), /tokenize + /detokenize, and Qwen 3.8's rule: a system message after the first is
#              refused with vLLM's own 400 error.
#   lamplight  /props carries a chat template that raises on a mid-chat system message (as Qwen 3.8's does), and
#              /apply-template; the same refusal if a mid-chat system message is sent anyway.
# Each refusal is logged with "refused"; kc_mock_check (harness.sh) fails the dry run on any.
# Use in a kit's mock: from mock_rules import gate_get, gate_post; call them first in do_GET / do_POST.
import json, os
MODE = os.environ.get('MOCK_SERVE', 'lamplight')
TEMPLATE = "{%- for m in messages %}{%- if m.role == 'system' and not loop.first %}{{ raise_exception('System message must be at the beginning.') }}{%- endif %}<|im_start|>{{ m.role }}\n{{ m.content }}<|im_end|>\n{%- endfor %}"

# MOCK_ARCH (Dec 1, setup check): what the mock says it serves. The pod sets it from the row's own kind, so a right row
# passes; set it by hand (e.g. MOCK_ARCH=qwen3 on a Gemma row) to see the setup check abort. gemma4: a Gemma-shaped
# template that puts <|think|> in the prompt when thinking is asked; anything else: the ChatML template above, which
# closes thinking with an empty <think></think> when it is asked off (as Qwen 3's does).
ARCH = os.environ.get('MOCK_ARCH', 'qwen3')
GEMMA_TEMPLATE = "{{ bos_token }}{%- if enable_thinking %}<|turn>system\n<|think|><turn|>\n{%- endif %}{%- for m in messages %}<|turn>{{ m.role }}\n{{ m.content }}<turn|>\n{%- endfor %}<|turn>model\n"

def _think(q):
    if ARCH.endswith('-stuck'): return True   # MOCK_ARCH=gemma4-stuck: a template that ignores the thinking switch
    v = (q.get('chat_template_kwargs') or {}).get('enable_thinking')
    return True if v is None else bool(v)

def _render(q):
    if ARCH.startswith('gemma'):
        return ('<|turn>system\n<|think|><turn|>\n' if _think(q) else '') + ''.join(f"<|turn>{m.get('role')}\n{m.get('content') or ''}<turn|>\n" for m in q.get('messages', [])) + '<|turn>model\n'
    return _render_chatml(q) + ('' if _think(q) else '<think>\n\n</think>\n\n')

def _render_chatml(q):
    return ''.join(f"<|im_start|>{m.get('role')}\n{m.get('content') or ''}{json.dumps(m.get('tool_calls')) if m.get('tool_calls') else ''}<|im_end|>\n" for m in q.get('messages', [])) + ('<tools>' + json.dumps(q['tools']) if q.get('tools') else '') + '<|im_start|>assistant\n'

def gate_get(h):
    if h.path.startswith('/props'):
        if MODE == 'vllm': h._send({'detail': 'Not Found'}, 404); return True
        h._send({'chat_template': GEMMA_TEMPLATE if ARCH.startswith('gemma') else TEMPLATE + '{# <think> #}', 'mock_arch': ARCH, 'default_generation_settings': {'n_ctx': 131072}}); return True
    return False

# MOCK_BAD_FORMAT=1 (Dec 1): the format check's warmup asks get a reply in a broken format (raw think and tool tags, no
# real call), as phone2's Gemma tune gave, so a dry run shows the check skips such a row. Other asks are untouched.
# MOCK_BAD_FORMAT=2: as 1, and every job step that offers tools (before a tool has run) gets its call as loose Gemma text
# (<|tool|>NAME{...}<tool_call|> after a think block) with no real call, so a dry run proves a text-call reader reads it.
BAD_FORMAT = os.environ.get('MOCK_BAD_FORMAT') in ('1', '2')
LOOSE_JOBS = os.environ.get('MOCK_BAD_FORMAT') == '2'

def gate_post(h, q, log):
    names = [t.get('function', {}).get('name') for t in q.get('tools') or []]
    if LOOSE_JOBS and names and not any(m.get('role') == 'tool' for m in q.get('messages') or []) and '[kit-common format check]' not in json.dumps((q.get('messages') or [{}])[0]):
        pick = next((n for n in names if 'list' in n), names[0])
        log.write(json.dumps({'loose_text_call': pick}) + '\n'); log.flush()
        h._send({'choices': [{'message': {'role': 'assistant', 'content': '<|think|>\nplan\n</think>\n<|tool|>' + pick + '{path:<|"|>.<|"|>}<tool_call|>'}, 'finish_reason': 'stop'}], 'usage': {'completion_tokens': 5, 'prompt_tokens': 50}})
        return True
    if BAD_FORMAT and '[kit-common format check]' in json.dumps((q.get('messages') or [{}])[0]):
        log.write(json.dumps({'format_check': 'bad-format reply'}) + '\n'); log.flush()
        h._send({'choices': [{'message': {'role': 'assistant', 'content': '<|think|>\nplan\n</think>\n<|tool|>list_folder{path:<|"|>Documents<|"|>}<tool_call|>'}, 'finish_reason': 'stop'}], 'usage': {'completion_tokens': 5, 'prompt_tokens': 50}})
        return True
    # Gemma 4's own template takes a system turn anywhere (it renders <|turn>system), so a Gemma mock doesn't refuse one
    if not ARCH.startswith('gemma') and any(m.get('role') == 'system' for m in (q.get('messages') or [])[1:]):
        log.write(json.dumps({'refused': 'system message after the first', 'path': h.path, 'mode': MODE}) + '\n'); log.flush()
        if MODE == 'vllm': h._send({'object': 'error', 'message': 'System message must be at the beginning.', 'type': 'BadRequestError', 'param': None, 'code': 400}, 400)
        else: h._send({'error': {'code': 500, 'message': 'System message must be at the beginning.', 'type': 'server_error'}}, 500)
        return True
    if h.path.startswith('/apply-template'):
        if MODE == 'vllm': h._send({'detail': 'Not Found'}, 404)
        else: h._send({'prompt': _render(q)})
        return True
    if h.path.startswith('/tokenize') and MODE == 'vllm':
        h._send({'tokens': [ord(c) for c in _render(q)], 'count': len(_render(q))}); return True
    if h.path.startswith('/detokenize') and MODE == 'vllm':
        h._send({'prompt': ''.join(chr(t) for t in q.get('tokens') or [])}); return True
    return False
