# Handoff: repository cleanup (8 Dec 2026)

Branch `claude/project-thread-c63ms3`. The owner approved every group of the cleanup proposal on 8 Dec 2026.

## What this pull request changes

- **Forge plans:** 29 one-off Bob-era run plans removed from `model-lab/forge/plans` (nothing in the code, the README or
  the tests named them; two trained facts into a model, against the rule that facts go through lookup). The 11 that are
  named stay.
- **Engine patches:** `model-lab/forge/pod/0014-live-control-vector.patch` and `0015-act-dump.patch` removed (engine
  changes belong in Lamplight). `run.sh` now skips a `pod:` patch name with a note; the act-dump and steering steps
  already skip themselves when the tool is missing. Both features are asked of Lamplight (between-projects page).
- **No device names or folder paths:** the job queue moved from `tools/npc-queue` to `tools/job-queue`, its handoff
  to `docs/handoffs/job-queue.md`, and prose names "the desktop" instead of a device. The old lock file's default path is
  now beside the queue folder (the same file on the installed machine), so no path is written in the scripts. The
  scheduled task is now "Lightsmith job queue runner"; `uninstall.ps1` also removes the task under its old name.
  Internal keys (the heartbeat environment key, the panel's request header, mutex names) are unchanged, so an installed
  queue keeps working.
- **Dead links:** `app/light/README.md` (a Bob path) now reads `README.md`; the Forge README says its v2 test lives in Bob.
- **Stale handoffs:** slice 6 and lab-run5 now say they are merged.

## Done outside this pull request

- PR #26 (handoff from the old project) closed with a comment.
- The 11 older open pull requests that conflict with main were handed back to their threads to refresh (#31 is
  refreshed by the MTP thread, since #43 stacks on it).
- The 12 staged brain-port branches were saved as a git bundle in the project's shared files before deletion.

## Code map

- [model-lab/MAP.md](../../model-lab/MAP.md): plans and the engine-patch note.
- [tools/job-queue/MAP.md](../../tools/job-queue/MAP.md): the renamed queue.
- Root `CODEMAP.md` is not on main yet (it is in PR #29); it must point at `tools/job-queue` when it lands.

## Left

- Deleting the 60 merged or retired branches: the cloud session cannot delete branches (the proxy refuses), so the
  owner or a local session does it from the list kept in the project's shared files.
- `.github/workflows/kit.yml` defaults `bob_ref` to a Bob pull request branch; check it once Bob's PR merges.
- Not yet checked in the app: n/a for the docs; the job queue scripts need a run of `test.ps1` on Windows.
