# tools/job-queue: map

Windows PowerShell scripts for the job queue on the desktop. Not part of the app build. Usage: README.md.

| File | What it holds |
|---|---|
| runner.ps1 | The runner. Settings and folders (top), `NpcQueue.JobObject` (C#, kills a job's whole tree), `Read-Job` (fields and refusals), `Take-Lock`/`Free-Lock` (the old lock file, created with CreateNew), `Start-QueuedJob`, `Finish-Job` (result files, lock, cleanup), `Check-Running`/`Check-One` (exit, time limit, heartbeat, cancel), `Why-Not` (GPU, RAM, disk fit), `Pause-Info`, `Pass` (one round, paused or bumped then oldest first), `Ensure-Panel`, `Write-Status` (status.json, status.txt), start-up recovery (jobs left in running\, a stale runner lock). |
| panel.ps1, panel.html | The panel on 127.0.0.1:8791: `Api-State`, `Api-Job` (input and live output), `Api-Machine` (GPU, RAM, disks, floors, lock, biggest processes), `Stop-ProcessTree`, pause/resume/cancel/bump/release-lock (POST, need the `X-Npc-Queue` header and our own Host). The page is panel.html, read on every visit: `renderTiles` (bars and line charts, inline SVG), `renderNow` (running, queued), `renderProcs`, `renderFinished` (strip, tabs, pages), `openCard`/`loadJob` (job card), `confirmButton` (two presses). |
| start-hidden.vbs | Starts runner.ps1 with no window; what the scheduled task runs. |
| Install job queue.cmd, install.ps1, uninstall.ps1 | Register or remove the scheduled task "Lightsmith job queue runner" (current user, no admin). |
| test.ps1 | Throwaway-queue test of the runner (fake lock, fake jobs), cleans up its folder and processes. |
| queue-config.example.json, example-job.json | Example settings and job file. |

Handoff: docs/handoffs/job-queue.md.
