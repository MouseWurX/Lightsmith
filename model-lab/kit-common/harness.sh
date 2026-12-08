# kit-common/harness.sh (Nov 30): the harness fixes every pod script shares, sourced, never copied.
# Needs: W (work folder with bob/ at HARNESS_SHA), OUT, and the kit's say/fail. KC = this folder.
# The owner asked why the fold bug happened: looped27b was cut from an older pod script before the families kit got the
# fix, and its dry run used a mock that accepted anything. Shared fixes live here now, and every dry run is strict.
KC=${KC:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)}
kc_version() { ( cd "$KC" && sha256sum system-notes.js fold-system.py mock_rules.py harness.sh prelaunch.py format_check.py setup_check.py 2>/dev/null | sha256sum | cut -c1-12 ); }
# Bob PR #409's system-notes.js + do-jobs: { alternate }, --fold-system on, look_closer/fold_system on each run
kc_fold() {
  cp "$KC/system-notes.js" "$W/bob/app/src/system-notes.js" || fail "kit-common fold: copy system-notes.js"
  python3 "$KC/fold-system.py" "$W/bob/app/model-lab/do-jobs.mjs" >>"$OUT/look-patch.log" 2>&1 || fail "kit-common fold: do-jobs not patched (see look-patch.log)"
  ( cd "$W/bob/app" && node --check model-lab/do-jobs.mjs ) || fail "kit-common fold: do-jobs syntax"
  say "kit-common $(kc_version): system-notes.js from Bob PR #409 ($(sha256sum "$W/bob/app/src/system-notes.js" | cut -c1-12)); vllm rows fold Bob's notes"
}
# do-jobs arguments for a row's server flags: vLLM can't show its template, so its rows fold from the first request
kc_row_args() { [[ "$1" == vllm* ]] && echo "--fold-system on"; }
# the mock server behaves like the row's real server
kc_mock_mode() { [[ "$1" == vllm* ]] && echo vllm || echo lamplight; }
# a dry run fails if the mock refused anything (the real server would have too)
kc_mock_check() {
  local n; n=$(cat "$OUT"/*/mock-requests.jsonl 2>/dev/null | grep -c '"refused"')
  [ "${n:-0}" = 0 ] || fail "MOCK: the strict mock refused $n requests the real server would refuse too (see */mock-requests.jsonl)"
  say "MOCK: strict mock refused nothing"
}
# Pre-launch check: kc_prelaunch MODELS INTENT [CAP]. The kit must define row_settings NAME FLAGS NOTE, echoing
# "effort look_closer fold keep sets" (the same function its main loop uses).
kc_prelaunch() {
  local mf=$1 intent=$2 cap=${3:-}
  [ -f "$intent" ] || { echo "PRELAUNCH REFUSED: no $intent (the kit's declared intent)"; return 1; }
  # Dec 3: every kit must go through kit-common/safety.sh (live mirror, save per job, dollar cap only, no self-delete)
  python3 "$KC/safety_check.py" "${KC_POD_SCRIPT:-$0}" "$intent" || return 1
  grep -v '^\s*#' "$mf" | grep -v '^\s*$' | while IFS='|' read -r n repo rev file nb sha flags fam note; do
    n=$(echo $n); repo=$(echo $repo); rev=$(echo $rev); file=$(echo $file); nb=$(echo $nb); sha=$(echo $sha); flags=$(echo $flags); note=$(echo $note)
    read -r e l f k s <<< "$(row_settings "$n" "$flags" "$note")"
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$n" "$repo" "$rev" "$file" "$nb" "$sha" "$flags" "$e" "$l" "$f" "$k" "$s"
  done | python3 "$KC/prelaunch.py" "$intent" "$cap" || return 1
  # Dec 1: every brain served as what it is (setup_check.py rows); refuses, never warns
  grep -v '^\s*#' "$mf" | grep -v '^\s*$' | while IFS='|' read -r n repo rev file nb sha flags fam note; do
    printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$(echo $n)" "$(echo $repo)" "$(echo $file)" "$(echo $flags)" "$(echo ${fam:-qwen})" "$(echo $note)"
  done | python3 "$KC/setup_check.py" rows
}
# kc_setup_check NAME URL GGUF REPO FILE FLAGS FAMILY BODY_JSON OUTDIR (Dec 1; the owner: "you did the gemma setup bug
# multiple times"): after a row's server starts and before its jobs, the served file's architecture, the server's chat
# template and the row's thinking switch (rendered through /apply-template) must match the row. Returns 1 on a mismatch:
# the kit stops the pod there (fail), before that row spends anything on jobs.
kc_setup_check() {
  local line rc
  line=$(python3 "$KC/setup_check.py" serve "$2" "$3" "${KC_GGUFPY:-$W/ll/gguf-py}" "$1" "$4" "$5" "$6" "$7" "$8" "$9" 2>&1); rc=$?
  say "$1: $line"; return $rc
}
# Format check (Dec 1; phone2's Gemma tune "scored" 2 and 0 of 65 because the server never read its reply format, and
# nothing caught it until the scores came home). The owner (Dec 1): "Flag only, never skip". kc_format_warmup NAME URL
# OUTDIR [BODY_JSON]: three short asks before a row's real jobs, sent with the row's own thinking and sampling fields.
# When replies hold raw template or think tags, or no tool ask gets a real call, it puts a FORMAT FLAG line in the
# summary. It never skips a row and never stops the pod: it always returns 0.
kc_format_warmup() {
  local n=$1 url=$2 out=$3 body=${4:-} line
  line=$(python3 "$KC/format_check.py" warmup "$url" "$out" "$body" 2>&1)
  say "$n: $line"; return 0
}
# kc_format_after NAME RUNS_JSONL OUTDIR: after a row's first set. Never stops a row; a "FORMAT FLAG" line in the summary
# marks a score that is a format fault until checked (tool calls under 0.5 a job, or raw tags in steps or answers).
kc_format_after() { say "$1: $(python3 "$KC/format_check.py" after "$2" "$3" 2>&1)"; }
