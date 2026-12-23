# kit-common/safety.sh (Dec 3 2026). The ONE place every rental's safety rules live, so a new kit can't miss them.
# Why: the owner, Dec 3: "every day we fix the same issues". Fixes landed in one kit or in memory and the next kit didn't
# have them. cm-her lost 1,101 runs (8.8 h, ~$47) because it packed only at the end and was deleted at its cap. wfs1's
# stage 2 ran 5.8 h (~$6.34) into a folder the fetch list didn't name, so none of it came home.
# Every pod script must:  source "$KC/safety.sh"; kc_safety_start "$OUT" [MORE_OUTPUT_DIRS...]  before its first job,
#                         kc_job_saved "$OUT" "$JOB_ID"                                      after every finished job.
# Pass EVERY output folder of EVERY stage to kc_safety_start (or keep them all under $OUT).
# kc_prelaunch (safety_check.py) and make-kit-zip.sh refuse any kit that doesn't. There is no override key.
# Rules enforced here:
#   1. Dollar cap only: CAP_USD must be set; no per-job or whole-run time limits.
#   2. Save per job: kc_job_saved stamps jobs-saved.txt and refreshes $OUT.ready after EVERY job, not per set.
#   3. Live mirror: every ${KC_LIVE_SECS:-90} s, new or changed files in ALL output folders, plus any other small file
#      the run wrote under ${KC_SCAN:-/workspace} (inputs, downloads, kit and $W skipped), go into an incremental
#      delta $OUT.live/NNNNNN.tgz; $OUT.live.sha changes with each delta. See kc_live_pack.
#   4. Final pack on any exit (done, error, cap stop, stall, kill signal), then $OUT.done with the final checksum.
#   5. The pod never deletes itself; only the laptop deletes, after its copy matches .live.sha.
#   6. Stall watchdog (below): stops the run within minutes when nothing real moves.
#   7. Download floor (Dec 6): every download goes through kc_download, which stops the run when it crawls.
kc_safety_start() {
  [ -n "${CAP_USD:-}" ] || { echo "SAFETY REFUSED: CAP_USD not set (the dollar cap is the only limit)"; return 1; }
  for v in JOB_TIMEOUT JOB_TIMEOUT_S RUN_TIMEOUT MAX_HOURS MAX_MINUTES; do
    [ -z "${!v:-}" ] || { echo "SAFETY REFUSED: $v is set; kits never time-limit jobs or runs, only CAP_USD"; return 1; }
  done
  [ $# -ge 1 ] || { echo "SAFETY REFUSED: kc_safety_start needs the output folder(s)"; return 1; }
  local d; KC_ROOTS=()
  for d in "$@"; do mkdir -p "$d"; KC_ROOTS+=("$(cd "$d" && pwd)"); done
  KC_OUT=${KC_ROOTS[0]}; : > "$KC_OUT/.kc-start"; printf '%s\n' "${KC_ROOTS[@]}" > "$KC_OUT/.kc-roots"
  # Dec 6: a stage run as a child script (or kc_download in one) finds the run to stop through these
  KC_MAIN_PID=$BASHPID; export KC_OUT KC_MAIN_PID; echo "$KC_MAIN_PID" > "$KC_OUT/.kc-main-pid"
  echo "$(date -u +%FT%TZ) safety start cap=\$${CAP_USD} live=${KC_LIVE_SECS:-90}s quiet-stop=${KC_STALL_SECS:-900}s download-floor=${KC_DL_MIN_MBS:-20}MB/s roots=${KC_ROOTS[*]}" >> "$KC_OUT/safety.log"
  ( while sleep "${KC_LIVE_SECS:-90}"; do kc_live_pack; done ) & KC_LIVE_PID=$!
  kc_watchdog & KC_WATCH_PID=$!
  # Dec 6: stop the loops' own sleeps too, so nothing is left running after the run
  trap 'kc_live_pack; pkill -TERM -P "$KC_LIVE_PID,$KC_WATCH_PID" 2>/dev/null; kill $KC_LIVE_PID $KC_WATCH_PID 2>/dev/null; { cat "$KC_OUT.live.sha" 2>/dev/null || echo none; } > "$KC_OUT.done"' EXIT
  trap 'kc_live_pack; exit 143' TERM INT HUP
}
# kc_watch_start OUT [MORE_DIRS...] (Dec 7, Lightsmith's Forge): the stall watchdog and the download floor only. The Forge
# keeps its own dollar and hour caps, its own exit trap and its own downloads to the PC (forge.mjs), so there is no live
# mirror (KC_NO_LIVE) and no trap here; the caller stops KC_WATCH_PID on exit and handles kc_stop's TERM (run.sh).
kc_watch_start() {
  [ $# -ge 1 ] || { echo "SAFETY REFUSED: kc_watch_start needs the output folder(s)"; return 1; }
  local d; KC_ROOTS=()
  for d in "$@"; do mkdir -p "$d"; KC_ROOTS+=("$(cd "$d" && pwd)"); done
  KC_OUT=${KC_ROOTS[0]}; KC_NO_LIVE=1; : > "$KC_OUT/.kc-start"; printf '%s\n' "${KC_ROOTS[@]}" > "$KC_OUT/.kc-roots"
  KC_MAIN_PID=$BASHPID; export KC_OUT KC_MAIN_PID KC_NO_LIVE; echo "$KC_MAIN_PID" > "$KC_OUT/.kc-main-pid"
  echo "$(date -u +%FT%TZ) safety start cap=\$${CAP_USD:-none} live=off quiet-stop=${KC_STALL_SECS:-900}s download-floor=${KC_DL_MIN_MBS:-20}MB/s roots=${KC_ROOTS[*]}" >> "$KC_OUT/safety.log"
  kc_watchdog & KC_WATCH_PID=$!
}
# kc_add_output DIR: a later stage that makes a new output folder registers it (the sweep would catch it anyway).
kc_add_output() { mkdir -p "$1"; KC_ROOTS+=("$(cd "$1" && pwd)"); printf '%s\n' "${KC_ROOTS[@]}" > "$KC_OUT/.kc-roots"; echo "$(date -u +%FT%TZ) add root $1" >> "$KC_OUT/safety.log"; }
# the background loops re-read the roots each tick, so folders added later are packed and watched too
kc_load_roots() { [ -f "$KC_OUT/.kc-roots" ] && mapfile -t KC_ROOTS < "$KC_OUT/.kc-roots"; }
# Files the run wrote outside every listed root (since safety start), so no stage's output is ever left behind.
# Dec 3 fix (gather5: the sweep packed downloads, TACO/Blender job data and the harness tree; 766 MB every 90 s): the
# sweep skips the kit, the work dir $W, KC_EXCLUDE (colon-separated) and input-looking folders, and only takes files
# under KC_STRAY_FILE_MB (default 50). Output that lives under $W must be passed to kc_safety_start/kc_add_output;
# safety_check.py refuses a kit that sets an output folder without doing so.
kc_strays() {
  local scan=${KC_SCAN:-/workspace} r args=() x kit
  [ -d "$scan" ] || return 0
  kit=$(cd "${KC:-.}/.." 2>/dev/null && pwd)
  for r in "${KC_ROOTS[@]}" "$kit" ${W:+"$(cd "$W" 2>/dev/null && pwd)"}; do [ -n "$r" ] && args+=(-path "$r" -prune -o); done
  IFS=: read -ra x <<< "${KC_EXCLUDE:-}"; for r in "${x[@]}"; do [ -n "$r" ] && args+=(-path "$(cd "$r" 2>/dev/null && pwd || echo "$r")" -prune -o); done
  find "$scan" "${args[@]}" \( -name .cache -o -name node_modules -o -name __pycache__ -o -name .git -o -name '.hf*' -o -name pip \
      -o -name venv -o -name .venv -o -iname '*download*' -o -name models -o -name hf -o -name data -o -name datasets -o -name jobs \
      -o -name kit -o -name kit-common -o -name ll -o -name llama.cpp -o -name bob -o -name harness -o -name lab \) -prune \
    -o -type f -newer "$KC_OUT/.kc-start" -size -"${KC_STRAY_FILE_MB:-50}"M ! -path "$KC_OUT.*" ! -name '*.tmp.*' -print 2>/dev/null
}
# Incremental live pack (Dec 3). Each tick packs only files new or changed since the last tick into
# $OUT.live/NNNNNN.tgz and adds a line to $OUT.live/manifest.txt; $OUT.live.sha is the manifest's sha256. Big
# append-only files (*.jsonl, *.log over KC_APPEND_MB, default 4) ship only their new bytes, as <path>.from-<offset>.
# The laptop pulls the new NNNNNN.tgz files and applies them in order with kit-common/kc_unpack.py (no full rebuilds,
# no big downloads). Size guard: strays over KC_STRAY_MAX_MB (default 50) in one tick are left out and named in a
# WARNING line in safety.log and $OUT.live/WARNINGS.txt (declare that folder instead); a whole delta over
# KC_LIVE_WARN_MB (default 100) logs a warning. Declared output is never dropped.
kc_live_pack() {
  [ -n "${KC_NO_LIVE:-}" ] && return 0   # kc_watch_start (the Forge): its own watcher brings the output home
  local L="$KC_OUT.live" r f sz off seq tmp st n strays_mb strays_new
  [ -d "$KC_OUT" ] || return 0
  mkdir -p "$L"
  ( flock 9
    kc_load_roots
    [ -f "$L/.mark" ] || touch -r "$KC_OUT/.kc-start" "$L/.mark"
    touch "$L/.mark.new"; st="$L/.stage.$BASHPID"; rm -rf "$st"; mkdir -p "$st/c"; : > "$st/whole.lst"; : > "$st/chunk.lst"
    kc_strays > "$KC_OUT/stray-files.txt.$BASHPID"
    if cmp -s "$KC_OUT/stray-files.txt.$BASHPID" "$KC_OUT/stray-files.txt"; then rm -f "$KC_OUT/stray-files.txt.$BASHPID"; strays_new=0
    else mv -f "$KC_OUT/stray-files.txt.$BASHPID" "$KC_OUT/stray-files.txt"; strays_new=1; fi
    strays_mb=$(xargs -r -d '\n' stat -c %s < "$KC_OUT/stray-files.txt" 2>/dev/null | awk '{s+=$1} END{print int(s/1048576)}')
    if [ "$strays_mb" -gt "${KC_STRAY_MAX_MB:-50}" ]; then
      [ "$strays_new" = 1 ] && echo "$(date -u +%FT%TZ) WARNING: ${strays_mb} MB of undeclared files (over KC_STRAY_MAX_MB=${KC_STRAY_MAX_MB:-50}) not packed; declare their folder with kc_add_output. Files: $(head -c 400 "$KC_OUT/stray-files.txt" | tr '\n' ' ')" | tee -a "$KC_OUT/safety.log" >> "$L/WARNINGS.txt"
      : > "$KC_OUT/stray-files.txt.use"
    else cp "$KC_OUT/stray-files.txt" "$KC_OUT/stray-files.txt.use"; fi
    { for r in "${KC_ROOTS[@]}"; do [ -d "$r" ] && find "$r" -type f -newer "$L/.mark" ! -name '*.tmp.*' ! -name stray-files.txt.use; done
      xargs -r -d '\n' -I{} find {} -newer "$L/.mark" < "$KC_OUT/stray-files.txt.use" 2>/dev/null; } | sort -u | while IFS= read -r f; do
      [ -f "$f" ] || continue; sz=$(stat -c %s "$f")
      off=$(awk -F'\t' -v p="$f" '$1==p{o=$2} END{print o+0}' "$L/.offsets" 2>/dev/null); off=${off:-0}
      if [[ "$f" == *.jsonl || "$f" == *.log ]] && [ "$sz" -gt $(( ${KC_APPEND_MB:-4} * 1048576 )) ] && [ "$off" -gt 0 ] && [ "$sz" -ge "$off" ]; then
        mkdir -p "$st/c$(dirname "$f")"; tail -c +$((off + 1)) "$f" | head -c $((sz - off)) > "$st/c$f.from-$off"; echo "${f#/}.from-$off" >> "$st/chunk.lst"
      else echo "${f#/}" >> "$st/whole.lst"; fi
      printf '%s\t%s\n' "$f" "$sz" >> "$st/newoff"
    done
    n=$(( $(wc -l < "$st/whole.lst") + $(wc -l < "$st/chunk.lst") ))
    if [ "$n" -gt 0 ]; then
      seq=$(printf '%06d' $(( $(cat "$L/manifest.txt" 2>/dev/null | wc -l) + 1 ))); tmp="$L/$seq.tgz.tmp.$BASHPID"
      if ! tar -czf "$tmp" -C / -T "$st/whole.lst" -C "$st/c" -T "$st/chunk.lst" 2> "$st/tar.err"; then
        # a file can change while tar reads it (exit 1, archive still whole); anything worse is retried next tick
        if [ $? -gt 1 ] || ! gzip -t "$tmp" 2>/dev/null; then
          echo "$(date -u +%FT%TZ) WARNING: live pack failed, retrying next tick: $(head -c 300 "$st/tar.err")" | tee -a "$KC_OUT/safety.log" >> "$L/WARNINGS.txt"
          rm -rf "$tmp" "$st" "$L/.mark.new" "$KC_OUT/stray-files.txt.use"; exit 0
        fi
      fi
      mv -f "$tmp" "$L/$seq.tgz"; sz=$(stat -c %s "$L/$seq.tgz")
      echo "$seq.tgz $(sha256sum "$L/$seq.tgz" | cut -c1-64) $sz $(date -u +%FT%TZ) files=$n" >> "$L/manifest.txt"
      [ "$sz" -gt $(( ${KC_LIVE_WARN_MB:-100} * 1048576 )) ] && echo "$(date -u +%FT%TZ) WARNING: live delta $seq is $((sz / 1048576)) MB (over KC_LIVE_WARN_MB=${KC_LIVE_WARN_MB:-100})" | tee -a "$KC_OUT/safety.log" >> "$L/WARNINGS.txt"
      sha256sum "$L/manifest.txt" | cut -c1-64 > "$KC_OUT.live.sha"; date -u +%FT%TZ > "$KC_OUT.live.when"
    fi
    # offsets and the mark move on only after a good pack, so a failed tick loses nothing
    [ -s "$st/newoff" ] && { cat "$L/.offsets" 2>/dev/null; cat "$st/newoff"; } | awk -F'\t' '{o[$1]=$2} END{for (k in o) print k "\t" o[k]}' > "$L/.offsets.new" && mv -f "$L/.offsets.new" "$L/.offsets"
    mv -f "$L/.mark.new" "$L/.mark"; rm -rf "$st" "$KC_OUT/stray-files.txt.use"
  ) 9> "$KC_OUT.live.lock"
}
# Stall watchdog (Dec 3; GLM and subagents2 ran to their caps making nothing. Reworked Dec 6: the Qwen 4 Bobs rerun
# passed every check, then its download crawled for 3 hours, 21 of 55 files, until the cap ran out. Its 5-minute
# "still running" beat lines kept the old 30-minute "nothing written" check happy the whole time.)
#   Quiet stop, ON: no real progress for KC_STALL_SECS (default 900 = 15 min). Real progress is a new or changed file in
#   an output folder that is not a heartbeat (KC_STALL_IGNORE, colon-separated names, default safety.log,
#   stray-files.txt*, *beat*, *heartbeat*), or the work folders (KC_WORK_DIRS, colon-separated, default $W) growing on
#   disk by at least KC_WORK_MIN_MB (default 1) since the last tick. A slow job that writes log lines or files never
#   trips it, so this is not a job time limit.
#   Download floor, ON: see kc_download.
#   No-saved-run stall, OFF unless KC_NORUN_SECS is set: no kc_job_saved for that long. It CAN stop a slow but
#   working job, which the "never time-limit jobs" rule forbids, so it stays off until the owner says otherwise.
# On a stall: kc_stop logs why, packs, stops the run's children and the run; the exit trap writes .done for the laptop.
kc_quiet_newest() {
  local r args=() pat
  IFS=: read -ra pat <<< "${KC_STALL_IGNORE:-safety.log:stray-files.txt*:*beat*:*heartbeat*}"
  for r in "${pat[@]}"; do [ -n "$r" ] && args+=(! -name "$r"); done
  find "${KC_ROOTS[@]}" -type f "${args[@]}" -printf '%T@\n' 2>/dev/null | sort -n | tail -1 | cut -d. -f1
}
# bytes the work folders really take on disk (allocated blocks, so a pre-sized empty file is not progress)
kc_work_bytes() {
  local d dirs=() x
  IFS=: read -ra x <<< "${KC_WORK_DIRS-${W:-}}"
  for d in "${x[@]}"; do [ -n "$d" ] && [ -d "$d" ] && dirs+=("$d"); done
  [ ${#dirs[@]} -gt 0 ] || { echo 0; return; }
  du -s -B1 -c "${dirs[@]}" 2>/dev/null | tail -1 | cut -f1
}
kc_watchdog() {
  local stall=${KC_STALL_SECS:-900} norun=${KC_NORUN_SECS:-} why now newest saved last wb prev_wb
  last=$(date +%s); prev_wb=$(kc_work_bytes)
  while sleep "${KC_WATCH_TICK:-60}"; do
    now=$(date +%s); why=; kc_load_roots
    newest=$(kc_quiet_newest); [ -n "$newest" ] && [ "$newest" -gt "$last" ] && last=$newest
    wb=$(kc_work_bytes); [ $((wb - prev_wb)) -ge $(( ${KC_WORK_MIN_MB:-1} * 1048576 )) ] && last=$now; prev_wb=$wb
    [ $((now - last)) -ge "$stall" ] && why="no real progress for $((now - last)) s (no new output or log line apart from heartbeats, and the work folders did not grow)"
    if [ -z "$why" ] && [ -n "$norun" ]; then
      saved=$(stat -c %Y "$KC_OUT/jobs-saved.txt" 2>/dev/null || stat -c %Y "$KC_OUT/safety.log")
      [ $((now - saved)) -ge "$norun" ] && why="no run saved for $((now - saved)) s"
    fi
    [ -n "$why" ] && kc_stop "STALL: $why"
  done
}
# kc_stop WHY (Dec 6): the one way a safety check ends a run, from the watchdog or from any stage, also a child script.
# Writes STOPPED.txt, packs, stops every process of the run except the live packer, then the run itself; the run's exit
# trap packs once more and writes .done, so the laptop pulls and only then deletes the pod.
kc_descendants() { local c; for c in $(ps -o pid= --ppid "$1" 2>/dev/null); do echo "$c"; kc_descendants "$c"; done; }
kc_stop() {
  local out=${KC_OUT:-${OUT:-}} main=${KC_MAIN_PID:-} me=$BASHPID p
  [ -n "$out" ] && [ -d "$out" ] || { echo "kc_stop: no output folder ($*)" >&2; exit 1; }
  echo "$(date -u +%FT%TZ) $*; packing and stopping (laptop pulls on .done)" | tee -a "$out/safety.log" >&2
  echo "$(date -u +%FT%TZ) $*" >> "$out/STOPPED.txt"
  [ -n "$main" ] || main=$(cat "$out/.kc-main-pid" 2>/dev/null)
  [ -f "$out/.kc-roots" ] && ( KC_OUT=$out; kc_load_roots; kc_live_pack )
  { [ -n "$main" ] && kill -0 "$main" 2>/dev/null; } || exit 1
  # every process of the run, deepest first, but not this shell or the live packer (the exit trap stops that one)
  for p in $(kc_descendants "$main" | tac); do
    [ "$p" = "$me" ] || [ "$p" = "${KC_LIVE_PID:-}" ] || kill -TERM "$p" 2>/dev/null
  done
  [ "$main" = "$me" ] && exit 1
  kill -TERM "$main" 2>/dev/null; exit 1
}
# kc_download DEST CMD [ARGS...] (Dec 6): runs a download and stops the whole run if it crawls. Every download in a kit
# goes through it: safety_check.py refuses a raw hf download, huggingface-cli download, snapshot_download,
# hf_hub_download, wget, aria2c or curl -o (a tiny one may carry the comment  # kc-small-download  on its line instead).
# Every KC_DL_TICK s (15) it reads how many bytes DEST really takes on disk and how many the pod has received
# (KC_NET_DEV, default /proc/net/dev; KC_DL_NET=0 skips it) and keeps the faster of the two. From KC_DL_GRACE_SECS (180)
# after the start, if the rate over the last KC_DL_WINDOW_SECS (300, or since the start if shorter) is under
# KC_DL_MIN_MBS (default 20 MB/s), it stops the download and calls kc_stop. A crawl like Dec 4's (about 2.5 MB/s) is
# stopped about 3 minutes in. Rates go to $OUT/download-rate.log once a minute. Returns the download's exit code when
# it ends by itself.
kc_net_rx() {
  [ "${KC_DL_NET:-1}" = 0 ] && { echo 0; return; }
  awk 'NR > 2 { sub(/^ +/, ""); split($0, a, /[: ]+/); if (a[1] != "lo") s += a[2] } END { printf "%.0f\n", s }' \
    "${KC_NET_DEV:-/proc/net/dev}" 2>/dev/null || echo 0
}
kc_dl_bytes() { du -s -B1 "$1" 2>/dev/null | cut -f1; }
kc_download() {
  [ $# -ge 2 ] || { echo "kc_download DEST CMD [ARGS...]" >&2; return 2; }
  local dest=$1; shift
  local out=${KC_OUT:-${OUT:?kc_download needs KC_OUT or OUT}} floor=${KC_DL_MIN_MBS:-20} win=${KC_DL_WINDOW_SECS:-300}
  local grace=${KC_DL_GRACE_SECS:-180} tick=${KC_DL_TICK:-15} t0 now p i k rate drate nrate span lastlog=0 rc
  local -a T D N
  mkdir -p "$dest"
  t0=$(date +%s); T=("$t0"); D=("$(kc_dl_bytes "$dest")"); N=("$(kc_net_rx)")
  echo "$(date -u +%FT%TZ) download start into $dest (floor $floor MB/s): $*" >> "$out/download-rate.log"
  "$@" & p=$!
  while kill -0 "$p" 2>/dev/null; do
    sleep "$tick"; kill -0 "$p" 2>/dev/null || break
    now=$(date +%s); T+=("$now"); D+=("$(kc_dl_bytes "$dest")"); N+=("$(kc_net_rx)")
    i=0; while [ $((now - T[i])) -gt "$win" ]; do i=$((i + 1)); done   # oldest sample inside the window
    span=$((now - T[i])); [ "$span" -gt 0 ] || continue
    drate=$(( (D[-1] - D[i]) / span )); nrate=$(( (N[-1] - N[i]) / span ))
    rate=$(( drate > nrate ? drate : nrate ))
    if [ $((now - lastlog)) -ge 60 ]; then
      lastlog=$now
      echo "$(date -u +%FT%TZ) $((rate / 1048576)) MB/s over $span s (disk $((drate / 1048576)), network $((nrate / 1048576))), $((D[-1] / 1048576)) MB in $dest" >> "$out/download-rate.log"
    fi
    if [ $((now - t0)) -ge "$grace" ] && [ "$rate" -lt $((floor * 1048576)) ]; then
      # freeze the download first so it can't start a new process between the listing and the kill
      kill -STOP "$p" 2>/dev/null; for k in $(kc_descendants "$p" | tac); do kill -TERM "$k" 2>/dev/null; done
      kill -TERM "$p" 2>/dev/null; kill -CONT "$p" 2>/dev/null
      echo "$(date -u +%FT%TZ) $((rate / 1048576)) MB/s over $span s, under the floor of $floor MB/s: $*" > "$out/DOWNLOAD-SLOW.txt"
      kc_stop "DOWNLOAD TOO SLOW: $((rate / 1048576)) MB/s over the last $span s into $dest (floor $floor MB/s, KC_DL_MIN_MBS)"
    fi
  done
  wait "$p"; rc=$?
  echo "$(date -u +%FT%TZ) download ended (exit $rc), $(( $(kc_dl_bytes "$dest") / 1048576 )) MB in $dest after $(( $(date +%s) - t0 )) s" >> "$out/download-rate.log"
  return $rc
}
kc_job_saved() {
  local out=$1 id=$2
  echo "$(date -u +%FT%TZ) $id" >> "$out/jobs-saved.txt"
  date -u +%FT%TZ > "$out.ready"
}
# Dec 20 (owner): every GGUF that goes to Hugging Face carries a standard quant type in its name (Q4_K_M, IQ2_XXS, Q8_0,
# MXFP4 ...), our own tags beside it, or the repo page can't tell the quant variants. Call before each upload:
#   kc_hf_name_ok FILE... || stop      (prints each bad name; imatrix files pass). From Bob PR 511.
kc_hf_name_ok() { python3 "$(dirname "${BASH_SOURCE[0]}")/hf_names.py" check "${@##*/}"; }
