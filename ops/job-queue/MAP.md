# ops/job-queue: map

Windows PowerShell scripts for the job queue on the desktop. Not part of the app build. Usage: README.md.

| File | What it holds |
|---|---|
| runner.ps1 | The runner. Settings and folders (top), `NpcQueue.JobObject` (C#, kills a job's whole tree), `Read-Job` (fields and refusals), `Take-Lock`/`Free-Lock` (the old lock file, created with CreateNew), `Start-QueuedJob`, `Finish-Job` (result files, lock, cleanup), `Check-Running`/`Check-One` (exit, time limit, heartbeat, cancel), `Why-Not` (GPU, RAM, disk fit), `Pause-Info` (hand pause, else the gaming pause), `Requeue-Job` (stop a job and put it back), `NpcQueue.Input` (C#: last mouse or key press, full screen), `In-Use`/`Check-Away`/`Make-Room` (`away_only` jobs: stop on use, step aside), `Game-Running`/`Check-Game`/`Run-GameHook` (gaming: pause, stop GPU and big-RAM jobs and re-queue them at the front, hook, resume after `game_close_seconds`), `Pass` (one round, paused or bumped then oldest first), `Ensure-Panel`, `Write-Status` (status.json, status.txt), start-up recovery (jobs left in running\, a stale runner lock). |
| panel.ps1, panel.html | The panel on 127.0.0.1:8791: `Api-State` (shows the runner's gaming pause when there is no pause file), `Api-Job` (input and live output), `Api-Machine` (GPU, RAM, lock, biggest processes), `Stop-ProcessTree`, pause/resume/cancel/bump/release-lock (POST, need the `X-Npc-Queue` header and our own Host). The page is panel.html. |
| start-hidden.vbs | Starts runner.ps1 with no window; what the scheduled task runs. |
| Install job queue.cmd, install.ps1, uninstall.ps1 | Register or remove the scheduled task "Lightsmith job queue runner" (current user, no admin). |
| test.ps1 | Throwaway-queue test of the runner (fake lock, fake jobs), cleans up its folder and processes. GitHub runs it: .github/workflows/job-queue.yml. |
| queue-config.example.json, example-job.json | Example settings and job file. |

Handoffs: docs/handoffs/job-queue.md, docs/handoffs/self-improvement.md (`away_only`).
