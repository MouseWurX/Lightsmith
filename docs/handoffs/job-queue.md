# job queue and runner

Asked by the owner on Dec 7, 2026 ("Build it now" on the queue proposal). Branch `claude/project-thread-jr5qa6`.

## Why

The old lock file (`bob-test-lock.txt`, beside the queue folder) only says "busy": no order, no RAM or disk check, and
every job polls on its own, so jobs got killed or stalled.

## What it is

- Queue folder `queue` on the desktop, beside the old lock file. One JSON file per job: name, thread, command, workdir, gpu, ram_gb,
  disk_gb, max_minutes, and the owner's go stamp (`go.by`, `go.at`). Format: `tools/job-queue/README.md`.
- One runner (`runner.ps1`), started by the per-user scheduled task "Lightsmith job queue runner" (every 5 minutes if not
  running, hidden through `start-hidden.vbs`, no admin). The only thing that starts queued jobs. Oldest job that fits
  first; one GPU job at a time; CPU jobs beside it when RAM fits.
- The runner honours the old lock file: a GPU job waits while it exists, then the runner creates it (CreateNew, so no
  race) and deletes it after. Anything outside the queue keeps using the lock file as before.
- Each job runs in a Windows job object (kill on close): its whole process tree dies when it ends, is stopped at
  `max_minutes`, is cancelled (`cancel\<id>`), or when the runner dies. Jobs left in `running\` by a dead runner are
  marked failed at the next start, and a stale runner-held lock is freed.
- Status: `status.txt` (phone) and `status.json` (scripts): running, next with why each waits, done with timings.
- Bump (`bump\<id>`) moves a waiting job to the front. Optional `est_minutes` shows in the status file. Optional
  `heartbeat_minutes`: the job touches the file in `NPC_QUEUE_HEARTBEAT`, or the runner stops it and frees the lock.
- RAM floor 3 GB of Available RAM (Task Manager's figure).
- This covers Models' ask A10 in docs/handoffs/between-projects.md (PR 88): tickets with needs and a hard limit, one
  first-come runner that takes the lock and cleans up, heartbeat, 3 GB floor, go once per ticket, status with cancel
  and bump, old lock still honoured, tested with dummy jobs.
- The go stamp is checked once (present, a real time, not in the future). A re-queue copies it; no new go needed.
- `refuse_paths` in the desktop's `queue-config.json` refuses jobs naming a path the owner keeps off limits (not in the repo).

## Panel (asked Dec 7, 1:45 PM)

The owner wants to see and control anything using the desktop directly. `panel.ps1` + `panel.html`: a page on
127.0.0.1:8791 (this PC only), started by the runner. Pause/resume (the pause records who and when; resume removes the
flag), every job's project, thread, time entered, input and live output, stop/cancel/move to front, and "This PC":
GPU use, RAM, the lock holder (Release) and every process using the GPU or the most RAM, queued or not, with Stop.
Jobs must now name `project` and `thread`.

## Dashboard redesign (asked Dec 14, 2026)

The owner said the queue was lost in the middle of a long page and one queued job sat against a huge finished list.
Branch `claude/project-thread-kwoewo`. The page now leads with GPU, graphics memory, RAM and disk tiles (bars with the
queue's floors marked, 10-minute line charts kept in the page), then Running and Queued side by side (progress against
estimate and limit, position and why each waits), then processes using the machine (six, Show all), then Finished
collapsed to a strip chart plus five per page with All / Failed / Refused tabs. Click a job for a side card with its
actions and live output. Stop, Cancel and Release lock take two presses (no browser dialogs). `Api-Machine` adds
`disks`, `reserve_ram_gb`, `reserve_disk_gb`; the page copes with an older panel that lacks them. `panel.ps1` now reads
`panel.html` on each visit.

Tested: the page against a mock API with sample data in headless Chromium, dark and light, no console errors, card
open and close, tabs and pages. Screenshots in project files `job-queue-dashboard/`. Not yet checked in the app on the
desktop: needs `panel.html` and `panel.ps1` copied into the live queue folder and the panel process restarted once
(not the runner). `panel.ps1` was not run here (no PowerShell in the cloud box).

## Code map

`tools/job-queue/MAP.md` (runner.ps1 functions, install/uninstall, test.ps1).

## How it was tested

`tools/job-queue/test.ps1` on the desktop: a throwaway queue in %TEMP% with a fake lock file, 22 checks (plain run and log,
refusals for no go / refused path / future go, exit code, time limit and no process left, a background child killed
after its job ends, RAM wait with reason, GPU waits on a foreign lock and leaves it alone, oldest GPU job first, the
runner holds then frees the lock, cancel, heartbeat stop and keep, bump, nothing left running). Then installed on the desktop and a tiny CPU job queued.
Result on the desktop, Dec 7: all 22 checks pass (after adding heartbeat, bump and the 3 GB floor). Earlier runs found and fixed: a log write racing a killed job (took the runner down), the job's own redirects being overridden (now a batch file per job), and RAM read as bare "free" (near zero on a busy machine; now Available, like Task Manager).

## Left to do

- No starvation guard: a big job that never fits can be passed by smaller ones. Add one if it bites.
- No VRAM check: GPU jobs are one at a time, which is the rule today.
- The task runs only while the owner is signed in to the desktop (Interactive logon; "run whether signed in or not" needs a
  saved password).

## Handoff

- Code tested on the desktop (22/22). Files are in the desktop's `queue` folder with the desktop's own `queue-config.json`.
- Next: run `install.ps1` there (registers the per-user task, no admin). The agent-side safety check refused to
  register a lasting scheduled task without the owner's explicit go, so it waits for that.
- Then queue a tiny CPU job and check `status.txt`.
