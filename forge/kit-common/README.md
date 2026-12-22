# kit-common: the harness fixes every pod kit shares (Nov 30)

Why: The owner asked why the fold bug happened. looped27b was cut from an older pod script before the families kit got
the fix (copied, not shared), and its dry run's mock server accepted anything, so nothing caught it.

- harness.sh: sourced by each pod script. kc_fold (Bob PR #409's system-notes.js + fold-system.py on do-jobs),
  kc_row_args (vLLM rows fold Bob's mid-chat notes), kc_mock_mode / kc_mock_check (strict dry runs), kc_prelaunch.
- fold-system.py: do-jobs edits, each applied once, skipped if already there (works on older patched trees too).
- mock_rules.py: every kit's mock server calls gate_get / gate_post first. MOCK_SERVE=vllm: no /props, refuses a
  system message after the first with vLLM's 400. MOCK_SERVE=lamplight: /props with a template that raises on one.
  A dry run fails if the mock refused anything.
- prelaunch.py: PRELAUNCH=1 bash <pod>.sh prints every row's effort, Look closer, fold, keep mode, model and sha, and
  refuses a launch that doesn't match the kit's intent.txt. The pod also runs it first, before any work.
- format_check.py (Dec 1, after phone2's Gemma tune scored 2 and 0 of 65 with its calls left as raw text). The owner:
  "Flag only, never skip". kc_format_warmup sends three short asks before a row's real jobs, with the row's own thinking
  and sampling, and kc_format_after reads the row's first set. Either puts a "FORMAT FLAG" line in the summary (raw
  template/think tags in replies, no real call on the tool asks, under 0.5 tool calls a job, raw tags in over 10% of
  steps or in any answer). Neither ever skips a row or stops a pod; a flagged score is read as a format fault until
  checked. MOCK_BAD_FORMAT=1 makes the mock answer the warmup in a broken format, =2 also writes every job's first call
  as loose Gemma text, so a dry run shows the flags.
- setup_check.py (Dec 1; the owner: "you did the gemma setup bug multiple times"; Gemma rows had run as family qwen, with
  Qwen thinking and sampling, in heretic-ab, phone2 and tunes-s). HARD, never a warning:
  * rows: kc_prelaunch refuses a launch where a brain wouldn't be served as what it is: GPT-OSS/DeepSeek rows must use
    their own family; a non-Qwen brain under family qwen must state ENV:BOB_ROW_THINK=on|off; a Gemma brain must have
    BOB_ROW_THINK=off and BOB_ROW_SAMPLING=gemma4 (or ENV:KC_SETUP=own with the reason in the note). Pods on the
    brain-jobs script (gemma-fix, gemma-twins-fix) and coremix run kc_prelaunch themselves before any work.
  * serve: kc_setup_check, after each row's server starts and before its jobs: the served file's architecture (GGUF
    header), the server's chat template (/props) and the row's thinking switch rendered through /apply-template must
    match the row (checked on the real Gemma 4 template: thinking off has no <|think|>, on has it). A mismatch stops
    the pod there. MOCK_ARCH_FORCE=qwen3 / gemma4-stuck in a dry run shows both aborts.
- make-kit-zip.sh KIT_DIR OUT_ZIP: zips a kit with kit-common inside it.

Kits on it: looped27b, families-jobs, gemma-fix (the format check is wired into gemma-fix first; other kits pick it up
by calling kc_format_warmup after their server starts and kc_format_after after a row's first set). Running pods are never changed; a kit picks this up at its next launch.

- safety.sh + safety_check.py (Dec 3; the owner: "every day we fix the same issues"; cm-her lost 1,101 runs at its cap).
  The ONE home for rental safety. Pod scripts must source $KC/safety.sh, call kc_safety_start $OUT before the first job
  (refuses without CAP_USD or with any JOB_TIMEOUT/RUN_TIMEOUT/MAX_HOURS key; starts a 90 s live pack to $OUT.live.tgz +
  .live.sha; packs again on any exit or kill) and kc_job_saved $OUT $ID after every job (refreshes $OUT.ready).
  kc_prelaunch and make-kit-zip.sh run safety_check.py and REFUSE a kit that skips any of it, wraps a job in timeout,
  lacks cap_usd in intent.txt, or deletes its own pod. No override key. The laptop deletes a pod only after its final
  pull matches the newest .live.sha.
  Stall watchdog (Dec 3): nothing written in $OUT for KC_STALL_SECS (default 1800 s) -> pack, .done, stop. KC_NORUN_SECS
  (no saved run for N s) is OFF by default because it can stop a slow, working job.
  Multi-stage (Dec 3, wfs1): kc_safety_start OUT [MORE_DIRS]; kc_add_output DIR for later stages. The live pack also
  sweeps any file the run wrote under ${KC_SCAN:-/workspace} (under 200 MB) and lists them in stray-files.txt.
  safety_check refuses an output variable set to a path outside /workspace that is not passed to either.
  Incremental pack (Dec 3, gather5 packed 766 MB of inputs every 90 s): the sweep skips the kit, $W, KC_EXCLUDE and input
  folders (downloads, models, hf, data, jobs, ll, harness...), files over KC_STRAY_FILE_MB (50). Each tick writes only new
  or changed files to $OUT.live/NNNNNN.tgz + manifest.txt; big append-only .jsonl/.log ship only new bytes. Undeclared
  strays over KC_STRAY_MAX_MB (50) are left out with a WARNING; a delta over KC_LIVE_WARN_MB (100) warns. Declared output
  is never dropped. LAPTOP: pull new files from $OUT.live/ (plus $OUT.live.sha, $OUT.done), run
  python kc_unpack.py <pulled .live dir> <mirror dir>; delete the pod only when its printed manifest sha equals $OUT.done.
  Output under $W must be passed to kc_safety_start/kc_add_output (safety_check refuses otherwise).
- Progress watchdog (Dec 6; the Qwen 4 Bobs rerun passed every check, then its download crawled for 3 hours, 21 of 55
  files, until the cap ran out; its 5-minute "still running" beat lines kept the 30-minute check quiet). The owner: every
  rental must stop itself within minutes when any step stalls.
  * kc_download DEST CMD...: every download goes through it. It reads DEST's real bytes on disk and the pod's received
    bytes (/proc/net/dev), keeps the faster, and from 3 minutes in stops the run if the last 5 minutes ran under
    KC_DL_MIN_MBS (default 20 MB/s). A Dec 4 style crawl (~2.5 MB/s) stops about 3 minutes in. Rates in
    $OUT/download-rate.log; the stop writes DOWNLOAD-SLOW.txt and STOPPED.txt.
  * Quiet stop: KC_STALL_SECS now 900 (15 min). Beat/heartbeat files and safety.log no longer count (KC_STALL_IGNORE);
    a step that grows the work folder ($W, or KC_WORK_DIRS) on disk does, so a silent merge or convert is not stopped.
  * kc_stop WHY: the one stop path (watchdog or any stage, also a child script): log, STOPPED.txt, pack, stop every
    process of the run, exit trap writes .done. The loops' own sleeps are stopped too, so nothing is left running.
  * safety_check.py now scans every .sh of the kit (not only the pod script) and refuses a raw hf download,
    huggingface-cli download, snapshot_download, hf_hub_download, wget, aria2c or curl -o without kc_download (a tiny
    fetch may carry "# kc-small-download"), KC_DL_MIN_MBS=0, and KC_STALL_SECS over 1800.
  * Proof: bash kit-common/test-watchdog.sh (Linux, about 75 s, no GPU, no network): a crawl, a beat-only stuck step,
    a fast download, a network-fast download, a slow logging job, a silent work-folder step, and the kit check.

- hf_names.py + kc_hf_name_ok (Dec 20; owner, via Models, handoffs issue 95; from Bob PR 511). Every GGUF that goes to
  Hugging Face carries a standard quant type in its file name (Q4_K_M, IQ2_XXS, Q8_0, MXFP4, BF16 ...), our own tags
  beside it, never instead: otherwise the repo page can't tell the quant variants. Pod scripts call kc_hf_name_ok
  before each upload; safety_check.py refuses a kit script that uploads without it; forge/pod/run.sh publish_dir
  checks every GGUF in the folder and refuses the upload on a bad name. `hf_names.py audit OWNER` lists names that
  break the rule; `hf_names.py rename REPO OLD=NEW` fixes them in one server-side commit.
