#!/bin/bash
# Smaller files and expert cuts on a rented GPU, started from the Lab, Rented jobs (brain/src/lab_rent.rs). From Bob's
# model-lab/forge/jobs/quants-pod.sh (commit 8fb590e).
# A cut (job kind "cut") counts which experts get used (llama-imatrix on general text or the person's lessons, sent by the
# PC), or takes a keep file from the PC, cuts with the Lab's cutter (cut-pod.mjs + lab-gguf.js), makes the running files,
# then WAITS for the person: Download to the PC, Upload to Hugging Face, or both (POST /pick from the PC). If nobody
# picks within the job's wait_min, it uploads when an upload repo was given, otherwise stops (the files go with the card).
# Downloads a Hugging Face model, makes a full-size GGUF, the running files picked (Q8_0 down to Q2_K), optionally with
# an importance matrix, and uploads each one to the Hugging Face repo picked, checking each upload. Nothing comes back
# to the PC but the log and the status: the model files live on Hugging Face.
#
# Safety comes from kit-common/safety.sh, as for every kit: a dollar cap only (CAP_USD), a 90 s live pack of $OUT, the
# stall watchdog (nothing written in $OUT for KC_STALL_SECS -> pack, stop), and the PC deletes the
# pod after its copy of $OUT matches $OUT.done (if Lightsmith is closed, the pod's own command removes it later). On top of that, this job's own crawl watchdog (the owner, Dec 6: the
# Dec 4 run lost $21 when a download crawled for 3 hours): while downloading, if fewer than CRAWL_MB megabytes arrive in
# CRAWL_MIN minutes, it stops at once with the reason, so the PC deletes the pod.
#
# The PC sends this script, safety.sh, hf_names.py and the job (JOB_JSON) gzipped and base64'd in the environment (JOB_KIT); see
# rent-job.mjs podCommand. Environment: HF_TOKEN (write), CAP_USD, PRICE_HR (the card's price, for the cost line).
set -uo pipefail
KC=${KC:-/workspace/kit/kit-common}
OUT=/workspace/pub/out           # small things only: status, logs, receipts. Served to the PC on port 8765.
W=/workspace/work                # the big files: download, GGUFs. Never packed.
mkdir -p "$OUT" "$W"
J() { python3 -c "
import json, sys
v = json.load(open('$W/job.json'))
for k in sys.argv[1].split('.'): v = v.get(k) if isinstance(v, dict) else None
print('' if v is None else ' '.join(map(str, v)) if isinstance(v, list) else ('on' if v is True else 'off' if v is False else v))" "$1"; }
# A container that restarts (RunPod restarts one whose command ends) must never run the job, and spend, twice.
if [ -f "$W/started" ]; then echo "this job already ran on this card; not running it again"; exit 0; fi
touch "$W/started"
printf '%s' "$JOB_JSON" > "$W/job.json"
T0=$(date +%s)
say() { echo "$(date -u +%FT%TZ) $*" | tee -a "$OUT/job.log"; }
# status.json: what the Lab shows. phase, step, detail, done/of, files uploaded, the reason if it stopped.
status() { python3 - "$@" <<'PY'
import json, os, sys, time
p = '/workspace/pub/out/status.json'
try: s = json.load(open(p))
except Exception: s = {}
for a in sys.argv[1:]:
    k, _, v = a.partition('=')
    if k == 'file': s.setdefault('files', []).append(json.loads(v))
    else: s[k] = v
s['at'] = int(time.time())
json.dump(s, open(p + '.tmp', 'w')); os.replace(p + '.tmp', p)
PY
}
stop_job() { say "STOPPED: $1"; status phase=stopped why="$1"; exit 3; }

# The PC reads $OUT over plain HTTP; the server writes when it was last asked (the PC watching) into $W, not $OUT, so
# being watched never looks like progress to the stall watchdog.
mkdir -p /workspace/pub "$W/in" "$W/ready"
# The server: GET /out/... (status, logs; nothing secret) for anyone; with the job's secret (X-Pick-Secret, sent only by
# the PC that rented the card): GET /files/<name> (the made files, with Range so a broken download resumes), POST
# /put/<name> (lessons.txt, keep.json, ready from the PC) and POST /pick (download, upload, both, done).
cat > "$W/serve.py" <<'PY'
import http.server, os, re, sys, time
W, PUB, SECRET = sys.argv[1], sys.argv[2], os.environ.get('PICK_SECRET', '')
class H(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **k): super().__init__(*a, directory=PUB, **k)
    def log_message(self, *a): open(W + '/.seen', 'w').write(str(int(time.time())))
    def ok(self): return SECRET and self.headers.get('X-Pick-Secret') == SECRET
    def do_GET(self):
        if not self.path.startswith('/files/'): return super().do_GET()
        name = self.path[7:]
        if not self.ok() or not re.fullmatch(r'[\w.-]{1,200}', name) or not os.path.isfile(f'{W}/ready/{name}'): return self.send_error(404)
        f = f'{W}/ready/{name}'; size = os.path.getsize(f); start = 0
        m = re.fullmatch(r'bytes=(\d+)-', self.headers.get('Range', ''))
        if m and int(m.group(1)) < size: start = int(m.group(1)); self.send_response(206); self.send_header('Content-Range', f'bytes {start}-{size - 1}/{size}')
        else: self.send_response(200)
        self.send_header('Content-Length', str(size - start)); self.send_header('Content-Type', 'application/octet-stream'); self.end_headers()
        with open(f, 'rb') as fh:
            fh.seek(start)
            while True:
                b = fh.read(8 << 20)
                if not b: break
                try: self.wfile.write(b)
                except Exception: return
    def do_POST(self):
        if not self.ok(): return self.send_error(403)
        n = int(self.headers.get('Content-Length', '0') or 0)
        if n > 64 << 20: return self.send_error(413)
        body = self.rfile.read(n)
        if self.path == '/pick':
            v = body.decode().strip()
            if v not in ('download', 'upload', 'both', 'done'): return self.send_error(400)
            open(W + '/pick.tmp', 'w').write(v); os.replace(W + '/pick.tmp', W + '/pick')
        elif re.fullmatch(r'/put/(lessons\.txt|keep\.json|ready)', self.path):
            open(f'{W}/in/{self.path[5:]}', 'wb').write(body)
        else: return self.send_error(404)
        self.send_response(200); self.send_header('Content-Length', '2'); self.end_headers(); self.wfile.write(b'ok')
http.server.ThreadingHTTPServer(('0.0.0.0', int(os.environ.get('SERVE_PORT', '8765'))), H).serve_forever()
PY
python3 "$W/serve.py" "$W" /workspace/pub >/dev/null 2>&1 &

source "$KC/safety.sh"
kc_safety_start "$OUT" || { status phase=failed why="safety refused: CAP_USD missing"; exit 1; }
status phase=setup step="Getting ready" cap_usd="$CAP_USD" price_hr="${PRICE_HR:-0}"
say "job: $(cat "$W/job.json" | tr -d '\n' | head -c 600)"

REPO=$(J source.repo); REV=$(J source.revision); REV=${REV:-main}
UP=$(J upload.repo); LEVELS=$(J levels); IMAT=$(J imatrix); KEEPBF=$(J keep_full); NAME=$(J name); KIND=$(J kind); KIND=${KIND:-quants}
CUTK=$(J cut.keep); CUTON=$(J cut.count_on); WAITMIN=$(J wait_min); WAITMIN=${WAITMIN:-60}
LL_REF=$(J lamplight); LL_REF=${LL_REF:-lamplight}
[ -n "$REPO" ] && [ -n "$LEVELS" ] || stop_job "the job is missing the model or the sizes"
[ "$KIND" = cut ] || [ -n "$UP" ] || stop_job "the job is missing the upload repo"
[ -n "${HF_TOKEN:-}" ] || stop_job "no Hugging Face key reached the card"
# Dec 20 (owner): every GGUF name on Hugging Face carries a standard quant type; check the names before anything costs time.
[ -z "$UP" ] || kc_hf_name_ok $(for q in $LEVELS; do echo "$NAME-$q.gguf"; done) \
  || stop_job "a file name has no standard quant type Hugging Face knows (such as Q4_K_M); pick standard sizes"
export HF_TOKEN HF_HUB_ENABLE_HF_TRANSFER=1 HF_HUB_DISABLE_PROGRESS_BARS=1

# 1. Upload check first, before anything costs time: write and read back one small file in the upload repo. (A cut with
# no upload repo is download-only, so there's nothing to check.)
pip install -q "huggingface_hub[hf_transfer]>=0.34,<1.0" 2>&1 | tail -1
[ -z "$UP" ] && say "no upload repo: the files can only come to the PC"
[ -z "$UP" ] || status step="Checking the upload works"
[ -z "$UP" ] || python3 - "$UP" <<'PY' || stop_job "the upload check failed on the card (see job.log)"
import sys, time, huggingface_hub as h
api = h.HfApi(); repo = sys.argv[1]
api.create_repo(repo, repo_type='model', private=True, exist_ok=True)
stamp = f'upload check from the rented card {time.strftime("%Y-%m-%d %H:%M:%S")}\n'
api.upload_file(path_or_fileobj=stamp.encode(), path_in_repo='upload-check.txt', repo_id=repo, commit_message='Upload check')
got = open(h.hf_hub_download(repo, 'upload-check.txt', force_download=True)).read()
assert got == stamp, 'read back a different file'
print('upload check ok')
PY
[ -z "$UP" ] || { say "upload check ok"; kc_job_saved "$OUT" upload-check; }

# 2. The tools (Lamplight's converter, llama-quantize, llama-imatrix, llama-gguf-split), built while the model downloads.
status step="Building the tools and downloading the model"
( set -e
  cd "$W"
  python3 -c "import urllib.request,shutil; shutil.copyfileobj(urllib.request.urlopen(urllib.request.Request('${LL_URL:-https://codeload.github.com/MouseWurX/Lamplight/tar.gz/$LL_REF}', headers={'User-Agent':'lightsmith-lab/1.0'}), timeout=300), open('ll.tgz','wb'))"
  mkdir -p ll && tar xzf ll.tgz -C ll --strip-components=1 --no-same-owner
  command -v cmake >/dev/null || pip install -q cmake
  CUDA=OFF; [ "$IMAT" = "on" ] && command -v nvcc >/dev/null && CUDA=ON
  LLS=ll; [ -f ll/llama.cpp/CMakeLists.txt ] && LLS=ll/llama.cpp   # Lamplight keeps llama.cpp in llama.cpp/ (Dec 2026)
  cmake -S "$LLS" -B ll/build -DGGML_CUDA=$CUDA -DCMAKE_CUDA_ARCHITECTURES=native -DLLAMA_CURL=OFF -DBUILD_SHARED_LIBS=OFF \
    -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_EXAMPLES=OFF -DLLAMA_BUILD_SERVER=OFF > tools-build.log 2>&1
  cmake --build ll/build --target llama-quantize llama-imatrix llama-gguf-split -j"$(nproc)" >> tools-build.log 2>&1
  pip install -q sentencepiece "protobuf>=4.21,<5" "transformers>=4.57" safetensors 2>&1 | tail -1
  if [ "$KIND" = cut ]; then   # node for the cutter
    python3 -c "import urllib.request,shutil; shutil.copyfileobj(urllib.request.urlopen('${NODE_URL:-https://nodejs.org/dist/v22.12.0/node-v22.12.0-linux-x64.tar.xz}', timeout=300), open('node.txz','wb'))"
    mkdir -p node && tar xJf node.txz -C node --strip-components=1 --no-same-owner
  fi
  # (set -e does nothing on the left of ||, so what was built is looked for)
  [ -x ll/build/bin/llama-quantize ] && [ -x ll/build/bin/llama-imatrix ] && [ -x ll/build/bin/llama-gguf-split ] && touch "$W/tools-ready"
) > "$W/tools.out" 2>&1 || touch "$W/tools-failed" &
TOOLS=$!

# Download, with the crawl watchdog: CRAWL_MB megabytes every CRAWL_MIN minutes, or stop.
CRAWL_MB=${CRAWL_MB:-1024}; CRAWL_MIN=${CRAWL_MIN:-10}
python3 - "$REPO" "$REV" > "$W/size.txt" 2>>"$OUT/job.log" <<'PY'
import sys, huggingface_hub as h
info = h.HfApi().model_info(sys.argv[1], revision=sys.argv[2], files_metadata=True)
print(sum((s.size or 0) for s in info.siblings if s.rfilename.endswith(('.safetensors', '.json', '.model', '.txt', '.jinja', '.py', '.tiktoken'))))
PY
WANT=$(cat "$W/size.txt" 2>/dev/null || echo 0)
status step="Downloading the model" want_bytes="$WANT"
( hf download "$REPO" --revision "$REV" --local-dir "$W/src" --include '*.safetensors' '*.json' '*.model' '*.txt' '*.jinja' '*.py' '*.tiktoken' > "$W/download.log" 2>&1 \
  || huggingface-cli download "$REPO" --revision "$REV" --local-dir "$W/src" --include '*.safetensors' '*.json' '*.model' '*.txt' '*.jinja' '*.py' '*.tiktoken' >> "$W/download.log" 2>&1 ) &
DL=$!
last=0; mark=$(date +%s); markBytes=0
while kill -0 $DL 2>/dev/null; do
  sleep 30
  have=$(du -sb "$W/src" 2>/dev/null | cut -f1); have=${have:-0}
  if [ "$have" != "$last" ]; then status got_bytes="$have"; echo "$(date -u +%FT%TZ) downloaded $((have / 1048576)) MB of $((WANT / 1048576)) MB" >> "$OUT/progress.log"; last=$have; fi
  now=$(date +%s)
  if [ $((now - mark)) -ge $((CRAWL_MIN * 60)) ]; then
    got=$(( (have - markBytes) / 1048576 ))
    if [ "$got" -lt "$CRAWL_MB" ]; then kill $DL 2>/dev/null; stop_job "the download crawled: only $got MB in the last $CRAWL_MIN minutes (needs $CRAWL_MB MB). Nothing more is spent; try again later or on another card."; fi
    mark=$now; markBytes=$have
  fi
done
wait $DL || stop_job "the download failed: $(tail -c 300 "$W/download.log" | tr '\n' ' ')"
say "downloaded $(( $(du -sb "$W/src" | cut -f1) / 1048576 )) MB"; kc_job_saved "$OUT" download

status step="Finishing the tools"
wait $TOOLS
[ -f "$W/tools-ready" ] || { tail -40 "$W/tools-build.log" >> "$OUT/job.log" 2>/dev/null; stop_job "the tools didn't build (the end of the build log is in job.log)"; }
B=$W/ll/build/bin; kc_job_saved "$OUT" tools

# 3. The full-size GGUF.
FULL=$W/$NAME-BF16.gguf
status step="Making the full-size file"
python3 "$W/ll/convert_hf_to_gguf.py" "$W/src" --outtype bf16 --outfile "$FULL" > "$OUT/convert.log" 2>&1 \
  || stop_job "the full-size file couldn't be made: $(tail -c 300 "$OUT/convert.log" | tr '\n' ' ')"
say "full-size file $(( $(stat -c %s "$FULL") / 1048576 )) MB"; kc_job_saved "$OUT" convert
rm -rf "$W/src"   # room for the running files

# 3b. The cut: count which experts get used (or take the PC's keep file), then cut with the Lab's cutter.
if [ "$KIND" = cut ]; then
  if [ "$CUTON" = lessons ] || [ "$CUTON" = file ]; then
    status step="Waiting for your lessons from the PC"
    for i in $(seq 1 120); do [ -f "$W/in/ready" ] && break; sleep 10; done
    [ -f "$W/in/ready" ] || stop_job "the PC never sent the lessons or the keep file (20 minutes)"
  fi
  if [ "$CUTON" = file ]; then
    [ -s "$W/in/keep.json" ] || stop_job "the keep file from the PC is empty"
    FROM=$W/in/keep.json
  else
    TXT=$W/in/lessons.txt
    if [ "$CUTON" != lessons ] || [ ! -s "$TXT" ]; then
      TXT=$W/calib.txt
      python3 -c "import urllib.request,shutil; shutil.copyfileobj(urllib.request.urlopen('${CALIB_URL:-https://gist.githubusercontent.com/bartowski1182/eb213dccb3571f863da82e99418f81e8/raw/calibration_datav3.txt}', timeout=120), open('$TXT','wb'))" \
        || stop_job "couldn't get the general text to count the experts on"
    fi
    status step="Counting which experts get used"
    "$B/llama-imatrix" -m "$FULL" -f "$TXT" -o "$W/counts.gguf" -c 4096 --chunks "${CUT_CHUNKS:-200}" --fit on > "$OUT/count.log" 2>&1 \
      || "$B/llama-imatrix" -m "$FULL" -f "$TXT" -o "$W/counts.gguf" -c 4096 --chunks "${CUT_CHUNKS:-200}" -ngl 0 >> "$OUT/count.log" 2>&1 \
      || stop_job "counting the experts failed: $(tail -c 300 "$OUT/count.log" | tr '\n' ' ')"
    FROM=$W/counts.gguf
  fi
  kc_job_saved "$OUT" count
  status step="Cutting the experts"
  CUT=$W/$NAME-cut-BF16.gguf
  "$W/node/bin/node" "$(dirname "$0")/cut-pod.mjs" "$FULL" "$CUT" "$CUTK" "$FROM" "$OUT/keep.json" > "$OUT/cut.log" 2>&1 \
    || stop_job "the cut failed: $(tail -c 300 "$OUT/cut.log" | tr '\n' ' ')"
  rm -f "$FULL"; FULL=$CUT
  say "cut file $(( $(stat -c %s "$FULL") / 1048576 )) MB"; kc_job_saved "$OUT" cut
fi

# 4. The importance matrix (optional): Bartowski's public calibration text, on the card.
IM=()
if [ "$IMAT" = "on" ]; then
  status step="Measuring which weights matter (importance matrix)"
  python3 -c "import urllib.request,shutil; shutil.copyfileobj(urllib.request.urlopen('${CALIB_URL:-https://gist.githubusercontent.com/bartowski1182/eb213dccb3571f863da82e99418f81e8/raw/calibration_datav3.txt}', timeout=120), open('$W/calib.txt','wb'))" \
    && { "$B/llama-imatrix" -m "$FULL" -f "$W/calib.txt" -o "$W/imatrix.gguf" -c 512 --fit on > "$OUT/imatrix.log" 2>&1 \
      || "$B/llama-imatrix" -m "$FULL" -f "$W/calib.txt" -o "$W/imatrix.gguf" -c 512 -ngl 0 >> "$OUT/imatrix.log" 2>&1; } \
    && IM=(--imatrix "$W/imatrix.gguf") && say "importance matrix ready" \
    || say "no importance matrix (see imatrix.log); the files are made without one"
  kc_job_saved "$OUT" imatrix
fi

# Upload one file (split over 45 GB, Hugging Face's limit is 50 GB), then check every part is there at its size.
upload() {
  local f=$1 parts=() p tries
  kc_hf_name_ok "$f" >> "$OUT/job.log" 2>&1 || { say "$(basename "$f") has no standard quant type in its name: not uploaded"; return 1; }
  if [ "$(stat -c %s "$f")" -gt $((45 * 1024 * 1024 * 1024)) ]; then
    "$B/llama-gguf-split" --split --split-max-size 45G "$f" "${f%.gguf}" >> "$OUT/job.log" 2>&1 || return 1
    rm -f "$f"; mapfile -t parts < <(ls "${f%.gguf}"-*-of-*.gguf)
  else parts=("$f"); fi
  for p in "${parts[@]}"; do
    for tries in 1 2 3; do
      python3 - "$UP" "$p" <<'PY' && break
import os, sys, huggingface_hub as h
api, repo, f = h.HfApi(), sys.argv[1], sys.argv[2]
api.upload_file(path_or_fileobj=f, path_in_repo=os.path.basename(f), repo_id=repo, commit_message=f'Add {os.path.basename(f)}')
info = api.model_info(repo, files_metadata=True)
size = {s.rfilename: s.size for s in info.siblings}.get(os.path.basename(f))
assert size == os.path.getsize(f), f'on Hugging Face it is {size} bytes, here {os.path.getsize(f)}'
print('uploaded and checked', os.path.basename(f))
PY
      [ $tries = 3 ] && return 1; sleep 30
    done >> "$OUT/job.log" 2>&1
    status file="{\"name\": \"$(basename "$p")\", \"bytes\": $(stat -c %s "$p")}"
  done
}

# 5. The running files, one at a time: make, upload, check, delete.
n=0; total=$(echo $LEVELS | wc -w)
for q in $LEVELS; do
  n=$((n + 1)); f=$W/$NAME-$q.gguf
  status step="Making $q ($n of $total)" done=$((n - 1)) of=$total
  "$B/llama-quantize" "${IM[@]}" "$FULL" "$f" "$q" > "$OUT/quantize-$q.log" 2>&1 || stop_job "$q couldn't be made: $(tail -c 300 "$OUT/quantize-$q.log" | tr '\n' ' ')"
  if [ "$KIND" = cut ]; then mv "$f" "$W/ready/"; say "$q made"; kc_job_saved "$OUT" "$q"; continue; fi
  status step="Uploading $q ($n of $total)"
  upload "$f" || stop_job "$q didn't upload after 3 tries (see job.log)"
  rm -f "$f" "${f%.gguf}"-*-of-*.gguf; say "$q uploaded and checked"; kc_job_saved "$OUT" "$q"
done
if [ "$KIND" = cut ]; then
  [ "$KEEPBF" = "on" ] && mv "$FULL" "$W/ready/"
  # Ask the person: every file with its size and checksum, then wait for the PC to say what to do.
  status step="Checking the files"
  python3 - <<'PY'
import hashlib, json, os
W = '/workspace/work'; out = []
for n in sorted(os.listdir(W + '/ready')):
    h = hashlib.sha256()
    with open(f'{W}/ready/{n}', 'rb') as f:
        for b in iter(lambda: f.read(16 << 20), b''): h.update(b)
    out.append({'name': n, 'bytes': os.path.getsize(f'{W}/ready/{n}'), 'sha256': h.hexdigest()})
json.dump(out, open(W + '/ready.json', 'w'))
PY
  python3 - <<'PY'
import json, os, time
p = '/workspace/pub/out/status.json'; s = json.load(open(p)); s['ready'] = json.load(open('/workspace/work/ready.json')); s['at'] = int(time.time())
json.dump(s, open(p + '.tmp', 'w')); os.replace(p + '.tmp', p)
PY
  status phase=waiting step="Ready: pick Download to this PC or Upload to Hugging Face" can_upload="$([ -n "$UP" ] && echo yes || echo no)" wait_min="$WAITMIN"
  say "the cut is ready; waiting up to $WAITMIN minutes for a pick"
  T1=$(date +%s); PICK=""
  while :; do
    [ -f "$W/pick" ] && PICK=$(cat "$W/pick")
    case "$PICK" in download|upload|both|done) break;; esac
    [ $(( $(date +%s) - T1 )) -ge $((WAITMIN * 60)) ] && break
    sleep 20; status waiting_s=$(( $(date +%s) - T1 ))
  done
  if [ -z "$PICK" ]; then
    if [ -n "$UP" ]; then PICK=upload; say "nobody picked in $WAITMIN minutes: uploading, so the work isn't lost"
    else stop_job "nobody picked Download in $WAITMIN minutes, and there's no upload repo, so the files go with the card"; fi
  fi
  say "picked: $PICK"
  if [ "$PICK" = upload ] || [ "$PICK" = both ]; then
    [ -n "$UP" ] || stop_job "Upload was picked but the job has no upload repo"
    n=0; total=$(ls "$W/ready" | wc -l)
    for f in "$W"/ready/*.gguf; do
      n=$((n + 1)); status phase=uploading step="Uploading $(basename "$f") ($n of $total)" done=$((n - 1)) of=$total
      upload "$f" || stop_job "$(basename "$f") didn't upload after 3 tries (see job.log)"; kc_job_saved "$OUT" "up-$n"
    done
  fi
  if [ "$PICK" = download ] || [ "$PICK" = both ]; then
    # The PC downloads /files/...; it posts "done" when its copies match the checksums.
    status phase=sending step="Sending the files to the PC"
    T2=$(date +%s)
    while [ "$(cat "$W/pick" 2>/dev/null)" != done ]; do
      sleep 20; status sending_s=$(( $(date +%s) - T2 ))
      seen=$(cat "$W/.seen" 2>/dev/null || echo "$T2")
      [ $(( $(date +%s) - seen )) -ge 1800 ] && stop_job "the PC stopped asking for the files for 30 minutes (Lightsmith closed?). Files already on Hugging Face stay there"
    done
    say "the PC has its copies"
  fi
  [ -f "$W/imatrix.gguf" ] && [ -n "$UP" ] && { [ "$PICK" = upload ] || [ "$PICK" = both ]; } && { cp "$W/imatrix.gguf" "$W/$NAME-imatrix.gguf"; upload "$W/$NAME-imatrix.gguf" || true; }
  status phase=done step="Done" pick="$PICK"
  say "all done in $(( ($(date +%s) - T0) / 60 )) min"; kc_job_saved "$OUT" done
  exit 0
fi
if [ "$KEEPBF" = "on" ]; then status step="Uploading the full-size file"; upload "$FULL" || stop_job "the full-size file didn't upload"; kc_job_saved "$OUT" full; fi
[ -f "$W/imatrix.gguf" ] && { cp "$W/imatrix.gguf" "$W/$NAME-imatrix.gguf"; upload "$W/$NAME-imatrix.gguf" || say "the importance matrix didn't upload (the model files did)"; }

# 6. A short model card, then done. The PC checks the repo again before it deletes the pod.
python3 - "$UP" "$REPO" "$IMAT" "$LEVELS" <<'PY' >> "$OUT/job.log" 2>&1
import sys, huggingface_hub as h
repo, src, imat, levels = sys.argv[1:5]
card = f"""---
base_model: {src}
tags: [gguf]
---
# {repo.split('/')[-1]}

GGUF files of [{src}](https://huggingface.co/{src}), made with Lamplight's tools ({'with' if imat == 'on' else 'without'} an importance matrix): {', '.join(levels.split())}.
"""
h.HfApi().upload_file(path_or_fileobj=card.encode(), path_in_repo='README.md', repo_id=repo, commit_message='Model card')
PY
status phase=done step="Done" done=$total of=$total
say "all done in $(( ($(date +%s) - T0) / 60 )) min"
kc_job_saved "$OUT" done
exit 0
