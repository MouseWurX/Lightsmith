#!/usr/bin/env bash
# kit-common/test-watchdog.sh (Dec 6): the dry run that proves the stall watchdog and the download floor, on any Linux
# box, with no GPU, no network and no money. Times are scaled down (seconds instead of minutes) through the same keys
# a kit would use. Each case runs a tiny pod script that sources safety.sh exactly like a real kit, then checks what
# happened. Every case cleans up its processes; the whole test leaves nothing running and deletes its temp folder.
#   bash kit-common/test-watchdog.sh        -> prints one line per check and "ALL n CHECKS PASSED", exit 0
set -u
KCDIR=$(cd "$(dirname "$0")" && pwd)
T=$(mktemp -d); PASS=0; FAIL=0
# every process a case starts carries KCWD_MARK in its environment, so a leftover is found even if renamed
marked() { grep -l "KCWD_MARK=$$" /proc/[0-9]*/environ 2>/dev/null | cut -d/ -f3; }
cleanup() { kill -TERM $(marked) 2>/dev/null; sleep 0.5; kill -KILL $(marked) 2>/dev/null; rm -rf "${T:?}"; }
trap cleanup EXIT
ok() { if eval "$2"; then PASS=$((PASS + 1)); echo "ok   $1"; else FAIL=$((FAIL + 1)); echo "FAIL $1"; fi; }

# run_case NAME STAGE_BODY [ENV...]: writes a pod script whose stage runs as a child script (as the Qwen 4 kit does),
# runs it with a 120 s guard, and leaves the case folder in $C.
run_case() {
  local name=$1 body=$2; shift 2
  C=$T/$name; mkdir -p "$C/kit" "$C/work" "$C/out"
  cat > "$C/kit/stage.sh" <<EOF
#!/usr/bin/env bash
# kcwd-test-$$ stage
source "\$KC/safety.sh"
beat() { "\$@" & local p=\$!; while kill -0 \$p 2>/dev/null; do sleep 1; echo "\$(date +%s) \$1 running" >> "\$OUT/beat.log"; done; wait \$p; }
$body
kc_job_saved "\$OUT" stage
EOF
  cat > "$C/kit/case-pod.sh" <<EOF
#!/usr/bin/env bash
# kcwd-test-$$ pod
source "\$KC/safety.sh"
kc_safety_start "\$OUT" || exit 1
bash "$C/kit/stage.sh" kcwd-test-$$ || { echo "stage failed" >> "\$OUT/steps.log"; exit 1; }
echo "finished" >> "\$OUT/steps.log"
EOF
  ln -s "$KCDIR" "$C/kit/kit-common"
  local t0=$(date +%s)
  ( cd "$C" && env KCWD_MARK=$$ KC="$C/kit/kit-common" OUT="$C/out" W="$C/work" KC_SCAN="$C" CAP_USD=1 KC_LIVE_SECS=2 KC_WATCH_TICK=1 \
      KC_STALL_SECS=8 KC_DL_TICK=1 KC_DL_GRACE_SECS=5 KC_DL_WINDOW_SECS=5 KC_DL_MIN_MBS=1 KC_DL_NET=0 "$@" \
      timeout 120 bash "$C/kit/case-pod.sh" kcwd-test-$$ > "$C/console.log" 2>&1 )
  RC=$?; SECS=$(( $(date +%s) - t0 ))
  sleep 1
  LEFT=$(marked | wc -l); [ "$LEFT" -eq 0 ] || ps -o pid,ppid,etimes,args -p "$(marked | paste -sd,)" > "$C/left.txt" 2>&1
}
# a fake download: writes RATE KB a second into DEST/model.bin for SECS seconds (0 = forever)
fake_dl() { echo "kc_download \"\$W/base\" bash -c 'for i in \$(seq 1 ${2:-100000}); do head -c \$(( $1 * 1024 )) /dev/urandom >> \"\$W/base/model.bin\"; echo \"\$i/${2:-?} files\" >> \"\$OUT/download.log\"; sleep 1; done; exit 0' kcwd-test-$$ >> \"\$OUT/download.log\" 2>&1 || exit 1"; }

# 1. the Dec 4 crawl: a download at 64 KB/s (floor 1 MB/s) that writes a progress line to its log every second
run_case crawl "$(fake_dl 64)"
ok "crawl: the run stops by itself (in ${SECS} s, under 30)" '[ $RC -ne 124 ] && [ $SECS -lt 30 ]'
ok "crawl: STOPPED.txt says the download was too slow" 'grep -q "DOWNLOAD TOO SLOW" "$C/out/STOPPED.txt"'
ok "crawl: DOWNLOAD-SLOW.txt written" '[ -s "$C/out/DOWNLOAD-SLOW.txt" ]'
ok "crawl: the run never reached its next step" '! grep -q finished "$C/out/steps.log" 2>/dev/null'
ok "crawl: .done written with the live pack sha for the laptop" '[ -s "$C/out.done" ] && [ "$(cat "$C/out.done")" = "$(cat "$C/out.live.sha")" ]'
ok "crawl: the rate log reached the live pack" 'tar -tzf "$(ls "$C/out.live/"*.tgz | tail -1)" >/dev/null && cat "$C/out.live/"*.tgz | tar -tzif - 2>/dev/null | grep -q download-rate.log'
ok "crawl: no process left running" '[ "$LEFT" -eq 0 ]'

# 2. a good download: 3 MB/s for 8 s, then done; the run goes on and finishes
run_case fast "$(fake_dl 3072 8)"
ok "fast: the run finishes" 'grep -q finished "$C/out/steps.log"'
ok "fast: nothing stopped it" '[ ! -e "$C/out/STOPPED.txt" ]'
ok "fast: no process left running" '[ "$LEFT" -eq 0 ]'

# 3. the network counter: disk barely grows (the file is written at the end), but the pod receives 4 MB/s
run_case net "( n=0; while :; do n=\$((n + 4194304)); printf 'Inter-|\n face |bytes\n    lo: 999999999 0\n  eth0: %s 0 0\n' \$n > \"\$W/netdev\"; sleep 1; done ) & NP=\$!
KC_DL_NET=1 KC_NET_DEV=\"\$W/netdev\" $(fake_dl 4 8)
kill \$NP"
ok "net: a download the network shows as fast is not stopped" 'grep -q finished "$C/out/steps.log" && [ ! -e "$C/out/STOPPED.txt" ]'
ok "net: no process left running" '[ "$LEFT" -eq 0 ]'

# 4. a stuck step kept "alive" only by beat lines (the Dec 4 way the old check was fooled)
run_case beat 'beat sleep 1000'
ok "beat: the run stops by itself (in ${SECS} s, under 30)" '[ $RC -ne 124 ] && [ $SECS -lt 30 ]'
ok "beat: STOPPED.txt says no real progress" 'grep -q "STALL: no real progress" "$C/out/STOPPED.txt"'
ok "beat: .done written" '[ -s "$C/out.done" ]'
ok "beat: no process left running" '[ "$LEFT" -eq 0 ]'

# 5. a slow but working job: one log line every 3 s for 20 s (quiet limit 8 s) is never stopped
run_case slowjob 'for i in 1 2 3 4 5 6 7; do echo "step $i" >> "$OUT/train.log"; sleep 3; done'
ok "slowjob: a slow job that keeps logging finishes" 'grep -q finished "$C/out/steps.log" && [ ! -e "$C/out/STOPPED.txt" ]'

# 6. a silent step that is writing a big file in the work folder (2 MB/s, no log lines) for 15 s is not stopped
run_case silent 'for i in $(seq 1 15); do head -c 2097152 /dev/urandom >> "$W/merged.bin"; sleep 1; done'
ok "silent: a step growing the work folder finishes" 'grep -q finished "$C/out/steps.log" && [ ! -e "$C/out/STOPPED.txt" ]'
ok "silent: no process left running" '[ "$LEFT" -eq 0 ]'

# 7. safety_check.py refuses a kit with a raw download and accepts kc_download or the small-download mark
K=$T/check; mkdir -p "$K"/raw "$K"/good "$K"/off "$K"/long
pod='source "$KC/safety.sh"; kc_safety_start "$OUT"; kc_job_saved "$OUT" x'
printf '%s\nhf download Qwen/Big --local-dir "$W/base"\n' "$pod" > "$K/raw/raw-pod.sh"
ok "check: a raw hf download in the pod script is refused" '! python3 "$KCDIR/safety_check.py" "$K/raw/raw-pod.sh" >/dev/null'
mkdir -p "$K/k2/stages"; printf '%s\nbash stages/get.sh\n' "$pod" > "$K/k2/two-pod.sh"
printf 'python -c "from huggingface_hub import snapshot_download; snapshot_download(\\"x\\")"\n' > "$K/k2/stages/get.sh"
ok "check: a raw snapshot_download in another script of the kit is refused" 'python3 "$KCDIR/safety_check.py" "$K/k2/two-pod.sh" | grep -q "stages/get.sh:1"'
printf '%s\nkc_download "$W/base" hf download Qwen/Big --local-dir "$W/base" >> "$OUT/dl.log" 2>&1\nhf download Qwen/Big tokenizer.json --local-dir "$W/t"  # kc-small-download\n' "$pod" > "$K/good/good-pod.sh"
ok "check: kc_download and the small-download mark pass" 'python3 "$KCDIR/safety_check.py" "$K/good/good-pod.sh" >/dev/null'
printf '%s\nexport KC_DL_MIN_MBS=0\n' "$pod" > "$K/off/off-pod.sh"
ok "check: turning the floor off is refused" '! python3 "$KCDIR/safety_check.py" "$K/off/off-pod.sh" >/dev/null'
printf '%s\nexport KC_STALL_SECS=7200\n' "$pod" > "$K/long/long-pod.sh"
ok "check: a quiet limit over 30 minutes is refused" '! python3 "$KCDIR/safety_check.py" "$K/long/long-pod.sh" >/dev/null'

# 8. Hugging Face names (Dec 20, owner; Bob PR 511): an upload needs kc_hf_name_ok first, and the name check knows its types
mkdir -p "$K"/up "$K"/upok
printf '%s\nhf upload me/x "$W/out" .\n' "$pod" > "$K/up/up-pod.sh"
ok "check: an upload without the name check is refused" 'python3 "$KCDIR/safety_check.py" "$K/up/up-pod.sh" | grep -q kc_hf_name_ok'
printf '%s\nkc_hf_name_ok "$W"/out/*.gguf || exit 1\nhf upload me/x "$W/out" .\n' "$pod" > "$K/upok/upok-pod.sh"
ok "check: an upload after kc_hf_name_ok passes" 'python3 "$KCDIR/safety_check.py" "$K/upok/upok-pod.sh" >/dev/null'
ok "names: the name check's self-test passes" 'python3 "$KCDIR/hf_names.py" self-test >/dev/null'
ok "names: kc_hf_name_ok refuses WICK-2.gguf and passes WICK-2-IQ2_XXS.gguf" '( source "$KCDIR/safety.sh"; ! kc_hf_name_ok /x/WICK-2.gguf >/dev/null && kc_hf_name_ok /x/WICK-2-IQ2_XXS.gguf )'

if [ $FAIL -eq 0 ]; then echo "ALL $PASS CHECKS PASSED"; else echo "$FAIL OF $((PASS + FAIL)) CHECKS FAILED (case folders: $T)"; trap - EXIT; kill $(marked) 2>/dev/null; exit 1; fi
