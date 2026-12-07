# tools/npc-queue: map

Windows PowerShell scripts for the job queue on npc. Not part of the app build. Usage: README.md.

| File | What it holds |
|---|---|
| runner.ps1 | The runner. Settings and folders (top), `NpcQueue.JobObject` (C#, kills a job's whole tree), `Read-Job` (fields and refusals), `Take-Lock`/`Free-Lock` (the old lock file, created with CreateNew), `Start-QueuedJob`, `Finish-Job` (result files, lock, cleanup), `Check-Running`/`Check-One` (exit, time limit, heartbeat, cancel), `Why-Not` (GPU, RAM, disk fit), `Pass` (one round, bumped then oldest first), `Write-Status` (status.json, status.txt), start-up recovery (jobs left in running\, a stale runner lock). |
| start-hidden.vbs | Starts runner.ps1 with no window; what the scheduled task runs. |
| Install job queue.cmd, install.ps1, uninstall.ps1 | Register or remove the scheduled task "npc job queue runner" (current user, no admin). |
| test.ps1 | Throwaway-queue test of the runner (fake lock, fake jobs), cleans up its folder and processes. |
| queue-config.example.json, example-job.json | Example settings and job file. |

Handoff: docs/handoffs/npc-queue.md.
