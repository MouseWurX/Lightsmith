#!/bin/bash
# Chat on a rented GPU, started from the Lab, Rented jobs (brain/src/lab_rent.rs, job kind "chat"). From Bob's
# model-lab/forge/jobs/chat-pod.sh (commit 8fb590e); the words and the engine's address are Lightsmith's.
# Downloads one running file (GGUF) from Hugging Face, starts Lamplight's llama-server with the whole model on the card
# and only lossless speed settings (every layer on the card, flash attention, one slot, the file read into memory,
# n-gram guessing that the model checks, so the words are the same), measures tokens a second, then serves the chat on
# port 8766 behind a per-job key that only the PC that rented the card has. The computer passes each chat through Lightsmith and
# saves the exchanges the person marks as lessons (thumbs up) or tests (thumbs down).
#
# Safety, as for every kit: kit-common/safety.sh (a dollar cap only; a 90 s live pack of $OUT; the stall watchdog:
# nothing written in $OUT for KC_STALL_SECS stops it, and a chat writes server.log on every message, so a chat left
# alone for that long stops). The computer deletes the pod when the person ends the chat, when it
# sits unused for the job's idle_min, at the cap, or when the card stops answering. If Lightsmith is closed, the pod's own command removes it (lab_rent.rs pod_cmd). The download has the crawl watchdog.
# Environment: JOB_JSON, HF_TOKEN (read is enough), CAP_USD, PRICE_HR, CHAT_KEY, CRAWL_MB, CRAWL_MIN.
set -uo pipefail
KC=${KC:-/workspace/kit/kit-common}
OUT=/workspace/pub/out
W=/workspace/work
mkdir -p "$OUT" "$W"
if [ -f "$W/started" ]; then echo "this job already ran on this card; not running it again"; exit 0; fi
touch "$W/started"
printf '%s' "$JOB_JSON" > "$W/job.json"
J() { python3 -c "
import json, sys
v = json.load(open('$W/job.json'))
for k in sys.argv[1].split('.'): v = v.get(k) if isinstance(v, dict) else None
print('' if v is None else ' '.join(map(str, v)) if isinstance(v, list) else ('on' if v is True else 'off' if v is False else v))" "$1"; }
say() { echo "$(date -u +%FT%TZ) $*" | tee -a "$OUT/job.log"; }
status() { python3 - "$@" <<'PY'
import json, os, sys, time
p = '/workspace/pub/out/status.json'
try: s = json.load(open(p))
except Exception: s = {}
for a in sys.argv[1:]:
    k, _, v = a.partition('=')
    s[k] = v
s['at'] = int(time.time())
json.dump(s, open(p + '.tmp', 'w')); os.replace(p + '.tmp', p)
PY
}
stop_job() { say "STOPPED: $1"; status phase=stopped why="$1"; exit 3; }

# Status files for the PC on 8765 (nothing secret in them). The chat itself is on 8766, behind CHAT_KEY.
mkdir -p /workspace/pub
( cd /workspace/pub && python3 -c "
import http.server, time
class H(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *a): open('$W/.seen', 'w').write(str(int(time.time())))
http.server.ThreadingHTTPServer(('0.0.0.0', 8765), H).serve_forever()" ) >/dev/null 2>&1 &

source "$KC/safety.sh"
kc_safety_start "$OUT" || { status phase=failed why="safety refused: CAP_USD missing"; exit 1; }
status phase=setup step="Getting ready" cap_usd="$CAP_USD" price_hr="${PRICE_HR:-0}"
REPO=$(J source.repo); FILE=$(J source.file); REV=$(J source.revision); REV=${REV:-main}; CTX=$(J ctx); CTX=${CTX:-32768}
GUESS=$(J guess); LL_REF=$(J lamplight); LL_REF=${LL_REF:-lamplight}
[ -n "$REPO" ] && [ -n "$FILE" ] || stop_job "the job is missing the model or its file"
[ -n "${CHAT_KEY:-}" ] || stop_job "no chat key reached the card"
export HF_TOKEN=${HF_TOKEN:-} HF_HUB_ENABLE_HF_TRANSFER=1 HF_HUB_DISABLE_PROGRESS_BARS=1
say "job: $(tr -d '\n' < "$W/job.json" | head -c 400)"
pip install -q "huggingface_hub[hf_transfer]>=0.34,<1.0" 2>&1 | tail -1

LL_BIN_URL=${LL_BIN_URL:-https://github.com/MouseWurX/lamplight/releases/download/lamplight-56b12359/lamplight-56b12359-linux-x64.tar.gz}

# 1. Lamplight's llama-server: the release build (with its CUDA libraries from pip) if the card runs it, else built
#    here from Lamplight's source for this card. In the background, while the model downloads.
( set -e
  cd "$W"
  python3 -c "import urllib.request,shutil; shutil.copyfileobj(urllib.request.urlopen(urllib.request.Request('$LL_BIN_URL', headers={'User-Agent':'lightsmith-lab/1.0'}), timeout=600), open('llbin.tgz','wb'))"
  [ -z "${LL_BIN_SHA:-}" ] || echo "$LL_BIN_SHA  llbin.tgz" | sha256sum -c - || { echo "the release build is not the file Lightsmith knows"; rm -f llbin.tgz; }
  mkdir -p llbin && tar xzf llbin.tgz -C llbin --strip-components=1 --no-same-owner
  # The CUDA libraries it was built with, from pip (55 and 56 name CUDA 12).
  if grep -aq 'libcudart\.so\.12' llbin/libggml-cuda.so; then
    pip install -q "nvidia-cuda-runtime-cu12" "nvidia-cublas-cu12" > pip-cuda.log 2>&1 || true
  else
    pip install -q "nvidia-cuda-runtime>=13,<14" "nvidia-cublas>=13,<14" > pip-cuda.log 2>&1 || true
  fi
  LIBS=$(python3 -c "
import glob, nvidia, os
print(':'.join(sorted({os.path.dirname(f) for p in nvidia.__path__ for f in glob.glob(os.path.join(p, '*', 'lib', 'lib*.so.*')) if os.path.basename(f).startswith(('libcudart.so.', 'libcublas.so.'))})))" 2>/dev/null || true)
  echo "$LIBS" > "$W/cuda-libs.txt"
  if LD_LIBRARY_PATH="$W/llbin:$LIBS" "$W/llbin/llama-server" --list-devices 2>&1 | tee "$W/devices.txt" | grep -qi cuda; then
    echo "$W/llbin" > "$W/server-dir.txt"
  else
    echo "the release build can't use this card; building Lamplight here"
    python3 -c "import urllib.request,shutil; shutil.copyfileobj(urllib.request.urlopen(urllib.request.Request('${LL_URL:-https://codeload.github.com/MouseWurX/Lamplight/tar.gz/$LL_REF}', headers={'User-Agent':'lightsmith-lab/1.0'}), timeout=300), open('ll.tgz','wb'))"
    mkdir -p ll && tar xzf ll.tgz -C ll --strip-components=1 --no-same-owner
    command -v cmake >/dev/null || pip install -q cmake
    LLS=ll; [ -f ll/llama.cpp/CMakeLists.txt ] && LLS=ll/llama.cpp   # Lamplight keeps llama.cpp in llama.cpp/ (Dec 2026)
    cmake -S "$LLS" -B ll/build -DGGML_CUDA=ON -DCMAKE_CUDA_ARCHITECTURES=native -DLLAMA_CURL=OFF -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_EXAMPLES=OFF > build.log 2>&1
    cmake --build ll/build --target llama-server -j"$(nproc)" >> build.log 2>&1
    echo "$W/ll/build/bin" > "$W/server-dir.txt"
  fi
  # (set -e does nothing on the left of ||, so what was built is looked for)
  [ -x "$(cat "$W/server-dir.txt")/llama-server" ] && touch "$W/server-ready"
) > "$W/server.out" 2>&1 || touch "$W/server-failed" &
SRV=$!

# 2. The model: one GGUF (or every part of a split one), with the crawl watchdog.
status phase=downloading step="Downloading the model"
PAT=$FILE; case "$FILE" in *-00001-of-*.gguf) PAT="${FILE%%-00001-of-*}-*-of-*.gguf";; esac
WANT=$(python3 - "$REPO" "$REV" "$PAT" <<'PY' 2>>"$OUT/job.log"
import fnmatch, sys, huggingface_hub as h
info = h.HfApi().model_info(sys.argv[1], revision=sys.argv[2], files_metadata=True)
print(sum((s.size or 0) for s in info.siblings if fnmatch.fnmatch(s.rfilename, sys.argv[3])))
PY
)
WANT=${WANT:-0}; status want_bytes="$WANT"
( hf download "$REPO" --revision "$REV" --local-dir "$W/model" --include "$PAT" > "$W/download.log" 2>&1 \
  || huggingface-cli download "$REPO" --revision "$REV" --local-dir "$W/model" --include "$PAT" >> "$W/download.log" 2>&1 ) &
DL=$!
CRAWL_MB=${CRAWL_MB:-1024}; CRAWL_MIN=${CRAWL_MIN:-10}; last=0; mark=$(date +%s); markBytes=0
while kill -0 $DL 2>/dev/null; do
  sleep 30
  have=$(du -sb "$W/model" 2>/dev/null | cut -f1); have=${have:-0}
  if [ "$have" != "$last" ]; then status got_bytes="$have"; echo "$(date -u +%FT%TZ) downloaded $((have / 1048576)) MB of $((WANT / 1048576)) MB" >> "$OUT/progress.log"; last=$have; fi
  now=$(date +%s)
  if [ $((now - mark)) -ge $((CRAWL_MIN * 60)) ]; then
    got=$(( (have - markBytes) / 1048576 ))
    if [ "$got" -lt "$CRAWL_MB" ]; then kill $DL 2>/dev/null; stop_job "the download crawled: only $got MB in the last $CRAWL_MIN minutes (needs $CRAWL_MB MB). Nothing more is spent; try again later or on another card."; fi
    mark=$now; markBytes=$have
  fi
done
wait $DL || stop_job "the download failed: $(tail -c 300 "$W/download.log" | tr '\n' ' ')"
M=$(find "$W/model" -name "$(basename "$FILE")" | head -1)
[ -n "$M" ] || stop_job "the download finished but $FILE isn't there"
say "downloaded $(( $(du -sb "$W/model" | cut -f1) / 1048576 )) MB"; kc_job_saved "$OUT" download

status phase=building step="Getting Lamplight ready for this card"
wait $SRV
[ -f "$W/server-ready" ] || { tail -30 "$W/server.out" "$W/build.log" >> "$OUT/job.log" 2>/dev/null; stop_job "Lamplight couldn't start on this card (the end of its log is in job.log)"; }
D=$(cat "$W/server-dir.txt"); export LD_LIBRARY_PATH="$D:$(cat "$W/cuda-libs.txt" 2>/dev/null)"
cat "$W/devices.txt" >> "$OUT/job.log" 2>/dev/null; kc_job_saved "$OUT" server

# 3. Start the chat: the whole model on the card, lossless speed settings only.
SPEC=(); [ "$GUESS" = "off" ] || SPEC=(--spec-type ngram-mod)
# Lamplight 55 can write broken text with Gemma 4 on CUDA; this key avoids it (engine/args.rs GEMMA4_KEY). 56 has the fix.
case "$LL_BIN_URL $(basename "$FILE" | tr '[:upper:]' '[:lower:]')" in *lamplight-55b*\ *gemma[-_]4*|*lamplight-55b*\ *gemma4*) export LLAMA_KQ_MASK_POS=0 ;; esac
status phase=loading step="Loading the model onto the card"
"$D/llama-server" -m "$M" -ngl 999 -fa on -c "$CTX" -np 1 --no-mmap --jinja --metrics "${SPEC[@]}" \
  --host 0.0.0.0 --port 8766 --api-key "$CHAT_KEY" > "$OUT/server.log" 2>&1 &
LS=$!
for i in $(seq 1 240); do
  kill -0 $LS 2>/dev/null || stop_job "Lamplight stopped while loading: $(tail -c 400 "$OUT/server.log" | tr '\n' ' ')"
  curl -sf -o /dev/null http://127.0.0.1:8766/health && break
  sleep 5
done
curl -sf -o /dev/null http://127.0.0.1:8766/health || stop_job "the model didn't load in 20 minutes"
ONCARD=$(grep -oE 'offloaded [0-9]+/[0-9]+ layers to GPU' "$OUT/server.log" | tail -1)
say "loaded: ${ONCARD:-layers on the card not reported}"
case "$ONCARD" in offloaded*) a=${ONCARD#offloaded }; a=${a%% layers*}; [ "${a%/*}" = "${a#*/}" ] || { kill $LS 2>/dev/null; stop_job "only $a layers fit on this card, so it would be slow. Pick a bigger card."; };; esac
kc_job_saved "$OUT" loaded

# 4. Measure: one answer of 200 words, read from Lamplight's own timings.
status step="Measuring the speed"
python3 - "$CHAT_KEY" > "$W/speed.json" 2>>"$OUT/job.log" <<'PY'
import json, sys, urllib.request
body = json.dumps({'messages': [{'role': 'user', 'content': 'Write a short story about a lighthouse keeper, about 200 words.'}], 'max_tokens': 256, 'temperature': 0.7}).encode()
r = urllib.request.urlopen(urllib.request.Request('http://127.0.0.1:8766/v1/chat/completions', data=body, headers={'Content-Type': 'application/json', 'Authorization': 'Bearer ' + sys.argv[1]}), timeout=600)
t = json.load(r).get('timings', {})
print(json.dumps({'tps': round(t.get('predicted_per_second', 0), 1), 'prefill_tps': round(t.get('prompt_per_second', 0), 1)}))
PY
TPS=$(python3 -c "import json; print(json.load(open('$W/speed.json'))['tps'])" 2>/dev/null || echo 0)
say "speed: $TPS tokens a second"
status phase=ready step="Ready to chat" tps="$TPS" on_card="${ONCARD:-}"
kc_job_saved "$OUT" ready

# 5. Serve until the PC deletes the card. status.at moves every minute, so the PC sees the card is alive; whether
#    anyone is chatting is server.log's business (the stall watchdog and the PC's idle rule).
IDLE=$(J idle_min); IDLE=${IDLE:-15}
while kill -0 $LS 2>/dev/null; do
  sleep "${CHAT_TICK:-60}"; idle=$(( $(date +%s) - $(stat -c %Y "$OUT/server.log") )); status idle_s=$idle
  # The PC ends an idle chat; this is the backstop if it can't (Lightsmith closed): stop serving; the pod's command then removes the pod.
  [ $idle -ge $((IDLE * 60 + 1800)) ] && { kill $LS 2>/dev/null; stop_job "nobody chatted for $((idle / 60)) minutes"; }
done
stop_job "Lamplight stopped: $(tail -c 300 "$OUT/server.log" | tr '\n' ' ')"
