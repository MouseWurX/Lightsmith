# kit-common/safety_check.py POD_SCRIPT [INTENT] (Dec 3 2026): refuses a kit that doesn't go through safety.sh.
# Called by kc_prelaunch (harness.sh) and make-kit-zip.sh. A refusal is final; there is no override key.
import sys, re
src = open(sys.argv[1], encoding='utf-8', errors='replace').read()
code = '\n'.join(l for l in src.splitlines() if not l.lstrip().startswith('#'))
bad = []
if not re.search(r'(source|\.)\s+["\']?\$\{?KC\}?/safety\.sh', code):
    bad.append('does not source kit-common/safety.sh')
if 'kc_safety_start' not in code:
    bad.append('never calls kc_safety_start (dollar-cap check + 90 s live mirror)')
if 'kc_job_saved' not in code:
    bad.append('never calls kc_job_saved after a job (save per job)')
# setup steps (self-tests, health checks, downloads) may have a timeout; jobs and runs may not.
# Mark any other setup step with the comment  # kc-setup-timeout  on the same line.
setup = re.compile(r'selftest|self-test|health|canary|curl|wget|kc-setup-timeout', re.I)
if any(re.search(r'\btimeout\s+(-\S+\s+)*[0-9]+[smhd]?\s+\S', l) and not setup.search(l)
       for l in src.splitlines() if not l.lstrip().startswith('#')):
    bad.append('wraps a job or run in `timeout` (only the dollar cap may stop a run)')
if re.search(r'runpodctl\s+(remove|stop)|podTerminate|/pods/\S*.*-X\s*DELETE', code):
    bad.append('deletes or stops its own pod (only the laptop deletes, after the final pull)')
# Dec 3 (wfs1: stage 2 wrote 5.8 h of output to a folder the fetch list never named; gather5: the stray sweep then
# packed 766 MB of inputs, so the sweep now skips $W, the kit and input folders): every output folder of every stage
# must be passed to kc_safety_start or kc_add_output, or sit inside one that is. A fetch list is never the source of
# truth for what comes home.
packed = ' '.join(re.findall(r'kc_(?:safety_start|add_output)\s+([^\n;&|]+)', code))
declared = set(re.findall(r'\$\{?(\w+)\}?', packed))
assign = {}
for m in re.finditer(r'^\s*(?:export\s+|local\s+|readonly\s+)?(\w*(?:OUT|RESULT|OUTDIR|DEST)\w*)=["\']?(/[^\s"\';]*|\$\{?\w+\}?[^\s"\';]*)', code, re.M):
    assign.setdefault(m.group(1), m.group(2))
def covered(var, seen=()):
    if var in declared: return True
    val = assign.get(var, '')
    if val and val in packed: return True
    base = re.match(r'^\$\{?(\w+)\}?/', val)
    return bool(base) and base.group(1) not in seen and covered(base.group(1), seen + (var,))
for var, val in assign.items():
    if not covered(var):
        bad.append(f'output folder {var}={val} is not passed to kc_safety_start/kc_add_output (and not inside one that is)')
if re.search(r'["\']?fetch["\']?\s*[:=]', code) and 'kc_safety_start' in code and not re.search(r'kc_safety_start\s+\S', code):
    bad.append('kc_safety_start is called without output folders')
# Dec 6 (Qwen 4 Bobs rerun: its download crawled for 3 hours and nothing stopped it): every download goes through
# kc_download, which stops the run under a rate floor. This checks the pod script and every other .sh of its kit
# (kit-common left out), since stages often live in their own scripts. A tiny fetch may carry  # kc-small-download.
import os
DL = re.compile(r'\bhf\s+download\b|huggingface-cli\s+download\b|\bsnapshot_download\s*\(|\bhf_hub_download\s*\('
                r'|\bwget\s|\baria2c\b|\bcurl\b.*\s-[a-zA-Z]*[oO]\b|\bcurl\b.*--(remote-name|output)\b')
kit_dir = os.path.dirname(os.path.abspath(sys.argv[1]))
scripts = [os.path.abspath(sys.argv[1])]
for root, dirs, files in os.walk(kit_dir):
    dirs[:] = [d for d in dirs if d not in ('kit-common', '.git', '__pycache__', 'node_modules')]
    scripts += [os.path.join(root, f) for f in sorted(files) if f.endswith('.sh') and os.path.join(root, f) not in scripts]
for path in scripts:
    for n, line in enumerate(open(path, encoding='utf-8', errors='replace').read().replace('\r\n', '\n').split('\n'), 1):
        if line.lstrip().startswith('#') or not DL.search(line): continue
        if 'kc_download' in line or 'kc-small-download' in line: continue
        bad.append(f'{os.path.relpath(path, kit_dir)}:{n} downloads without kc_download (no rate floor): {line.strip()[:120]}')
    for m in re.finditer(r'\bKC_DL_MIN_MBS=["\']?0+(?:\.0*)?["\']?(?=\s|$)', open(path, encoding='utf-8', errors='replace').read()):
        bad.append(f'{os.path.relpath(path, kit_dir)} sets KC_DL_MIN_MBS to 0 (turns the download floor off)')
    for m in re.finditer(r'\bKC_STALL_SECS=["\']?([0-9]+)', open(path, encoding='utf-8', errors='replace').read()):
        if int(m.group(1)) > 1800: bad.append(f'{os.path.relpath(path, kit_dir)} sets KC_STALL_SECS={m.group(1)} (over 30 minutes)')
# Dec 20 (owner: HF couldn't tell the quant variants of WICK-2.gguf and friends): a kit script that uploads to Hugging
# Face must check each GGUF name first with kc_hf_name_ok (or hf_names.py check), so every name carries a standard
# quant type (Q4_K_M, IQ2_XXS ...) beside our own tags. From Bob PR 511.
UP = re.compile(r'\bhf\s+upload\b|huggingface-cli\s+upload\b|\bupload_file\s*\(|\bupload_folder\s*\(|\bcreate_commit\s*\(')
for path in scripts:
    text = open(path, encoding='utf-8', errors='replace').read()
    live = '\n'.join(l for l in text.splitlines() if not l.lstrip().startswith(('#', 'def ')))  # a dry run's fake HF defines upload_file
    if UP.search(live) and not re.search(r'kc_hf_name_ok|hf_names\.py\s+check', live):
        bad.append(f'{os.path.relpath(path, kit_dir)} uploads to Hugging Face without kc_hf_name_ok (standard quant type in each GGUF name)')
if len(sys.argv) > 2:
    intent = open(sys.argv[2]).read()
    if not re.search(r'^\s*cap_usd\s*=\s*[0-9.]+', intent, re.M):
        bad.append('intent.txt has no cap_usd')
if bad:
    print('SAFETY REFUSED (' + sys.argv[1] + '):')
    for b in bad: print('  ' + b)
    sys.exit(1)
print('SAFETY OK: safety.sh, live mirror, save per job, dollar cap only, no self-delete, downloads under a rate floor')
