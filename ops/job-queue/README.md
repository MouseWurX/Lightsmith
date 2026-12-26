# job queue

One queue folder and one runner for long jobs on the GPU desktop. The runner is the only thing that starts
queued jobs. It picks the oldest job whose needs fit right now, takes the GPU lock itself, runs the job, stops it at
its longest run time, kills every process the job started, frees the lock, and keeps a status file.

Installed on the GPU desktop in a `queue` folder beside the old lock file (copy this folder there, then run `install.ps1` once).

## Queue a job

Write one JSON file into `queue\jobs\`, named `<yyyyMMdd-HHmmss>-<short-name>.json`. Write it under another name
first (such as `.json.part`) and rename it, or just write it: the runner ignores files changed in the last 3 seconds.

```json
{
  "name": "lab heal run 3",
  "project": "Lightsmith",
  "thread": "Lab heal and WickTrim",
  "queued_by": "Claude, thread session",
  "command": "powershell -NoProfile -ExecutionPolicy Bypass -File run-heal.ps1",
  "workdir": "D:\\Work\\lab-kit-steps",
  "gpu": true,
  "ram_gb": 12,
  "disk_gb": 20,
  "est_minutes": 40,
  "max_minutes": 90,
  "heartbeat_minutes": 5,
  "go": { "by": "owner", "at": "2026-12-07T03:10:00-07:00", "note": "tapped Run it on the decision card" }
}
```

| Field | Meaning |
|---|---|
| `name` | Short name shown in the status file. Required. |
| `project` | The project that owns the job (Lightsmith, Bob, Models, Lamplight...). Required. |
| `thread` | The thread in that project that owns it, so anyone knows whom to ask. Required. |
| `queued_by` | Optional. Who wrote the file (which agent or person). |
| `command` | One line, run as a batch file (`logs\<id>.cmd`) by `cmd.exe` in `workdir`, so write `%%` for a literal `%`. Its own redirects work; everything else goes to `logs\<id>.log`. Required. |
| `workdir` | Folder it runs in. Must exist. Defaults to the queue folder. |
| `gpu` | `true` if it uses the graphics card. Only one GPU job runs at a time, and only when the old lock file is free. |
| `ram_gb` | RAM it needs at its peak, in GB. Required. |
| `disk_gb` | Free disk it needs on the drive of `workdir`, in GB. Required (0 if none). |
| `max_minutes` | Its longest run time. The runner stops it after this. Required. |
| `est_minutes` | Optional. Its usual run time, shown in the status file. |
| `heartbeat_minutes` | Optional. If set, the job must touch the file named in `NPC_QUEUE_HEARTBEAT` at least this often (for example every minute with a limit of 5), or the runner stops it and frees the lock. For jobs that can hang without exiting. |
| `game` | Optional. `"keep"`: the job keeps running while a game runs instead of being stopped and re-queued (its clock and heartbeat wait for the game). For a job whose own load the game hook takes care of, such as a sandbox VM batch. |
| `away_only` | Optional. `true`: runs only while nobody uses the desktop (see "While the desktop is free"). |
| `not_before`, `until` | Optional. Times with their offset. The job doesn't start before the first; at the second it is stopped, or taken off the list if it is waiting, and goes to `done\`. |
| `go` | The owner's go: `by`, `at` (a time with its offset, not in the future) and an optional `note`. Required. Given once, when the job is first queued: a re-queue copies the same stamp and never needs a new go. |
| `queued_at` | Optional. When it was entered; defaults to the file's time. Order is oldest first. |

The job gets `NPC_QUEUE_JOB=<id>` in its environment.

## What the runner does

- Every 10 seconds: checks running jobs (finished, past `max_minutes`, or cancelled), then goes through waiting jobs
  bumped first, then oldest first, and starts each one that fits:
  - GPU job: no other GPU job running, and the old lock file (`bob-test-lock.txt` beside the queue folder, or `lock_path`) does not exist. It then creates
    that file itself (`queue-runner (job ..., thread ...), step: ..., started ...`) and deletes it when the job ends.
    Anything outside the queue keeps using the lock file the old way, and the runner waits for it. A lock the runner wrote itself is freed on any pass where none of its GPU jobs runs, so it can't go stale.
  - RAM: `ram_gb` fits in free RAM, and all running jobs' `ram_gb` together fit in total RAM, keeping 3 GB free (the floor). RAM means Available RAM, the Task Manager figure.
  - Disk: `disk_gb` plus what running jobs on the same drive asked for fits, keeping 10 GB free.
  - CPU jobs run beside a GPU job when they fit.
- Each job runs inside a Windows job object: when it ends, is stopped, or the runner itself dies, every process it
  started is killed. Waiting jobs are only files, so nothing can kill them.
- Refuses (moves to `rejected\` with the reason) a job with a missing field, no go stamp, a missing `workdir`, or a
  command or folder that names a path in `refuse_paths` (in `queue-config.json`).

## Panel

`panel.ps1` serves a page at http://127.0.0.1:8791 on the desktop (this PC only; `panel_port` in `queue-config.json`). The
runner starts it. It shows:

- The queue state: running, paused (by whom, when) or runner not running. Pause stops new jobs from starting; running
  jobs carry on. Resume removes the pause flag. A pause from the panel is recorded as `owner_name` from the config.
- This PC: graphics card use, RAM, the GPU lock holder (with Release), and every process using the GPU or the most RAM,
  queued or not, with Stop (ends that process and everything it started; Windows' own processes and the runner are
  refused).
- Each job's project, thread, time entered, input (command, folder, needs, time, go) and its output, live while it
  runs. Stop a running job, move a waiting job to the front, cancel it.

Pause by hand: write `paused` in the queue folder as `{"by": "...", "at": "...", "from": "..."}`. Delete it to resume.

## Gaming

While Star Citizen or the RSI Launcher runs (`game_processes` in `queue-config.json`), the queue frees the desktop:

- Nothing new starts. The panel and `status.txt` say "paused for gaming" and since when.
- Running GPU jobs, and any job needing `game_stop_ram_gb` (8) GB of RAM or more, are stopped and put back at the
  front of the queue with the same go. Their log says so, and the job file counts it in `game_stops`.
- Jobs left running (small ones, and any job with `"game": "keep"`, such as a batch whose VM the hook saves) keep
  going, but the time a game runs doesn't count against their `max_minutes` or their heartbeat.
- `game_hook`, if set, runs with `pause` when the game opens and `resume` when it closes, for example to save and
  restore a sandbox VM. Its output goes to `logs\game-hook.log`.
- The queue resumes once the game programs have stayed closed for `game_close_seconds` (60), so a launcher that
  restarts itself doesn't resume it. The runner checks the running programs at every pass and keeps no remembered
  state, so a launcher that closes and reopens, or a runner restart mid-game, can't leave it thinking it is already paused.

Set `game_processes` to `[]` to turn this off. A hand pause (`paused` file) works as before and is kept separate.

## While the desktop is free

A job with `"away_only": true` never gets in the way:

- It starts once nobody has touched the mouse or keyboard for `away_quiet_minutes` (15), no game or other full-screen
  program is up, and its hours (`not_before` to `until`) have begun.
- The runner looks every second. The moment the desktop is used, or a game opens, the job is stopped with everything it
  started and put back on the list with the same go (`away_stops` counts it). It starts again after another quiet
  `away_quiet_minutes`. So the job must save as it goes and carry on from there.
- Every other job goes first. One that needs its place stops it, at most once in 30 minutes for each waiting job.

## Folders and files

| Path | What |
|---|---|
| `jobs\` | Waiting jobs. |
| `running\` | Running jobs (moved here at start). |
| `done\`, `failed\` | Finished jobs: the job plus `result`, `exit_code`, `started`, `ended`, `minutes`, `log`. |
| `rejected\` | Refused or cancelled-before-start jobs, with `refused` (the reason). |
| `cancel\` | Create an empty file named `<id>` to cancel that job, waiting or running. |
| `bump\` | Create an empty file named `<id>` to move a waiting job to the front. |
| `logs\<id>.log` | The job's output. `logs\runner.log` is the runner's own log. |
| `status.txt` | Plain status for a phone: GPU lock, free RAM, running, next (with why each waits), done. |
| `status.json` | The same, for scripts. |
| `paused` | Present while the queue is paused: who, when, from where. |
| `queue-config.json` | `lock_path`, `reserve_ram_gb`, `reserve_disk_gb`, `refuse_paths`, `keep_done`, `owner_name`, `panel_port`, `game_processes`, `game_close_seconds`, `game_stop_ram_gb`, `game_hook`, `away_quiet_minutes`, `announce` (`true`: the runner writes this folder's path to `%LOCALAPPDATA%\Lightsmith\job-queue.txt`, where the app finds the queue). |
| `logs\game-hook.log` | Output of `game_hook` at each game open and close. |

Times are the desktop's local time with their offset.

## Install, remove, test

- `Install job queue.cmd`: double-click to run install.ps1 (the owner runs this; agent safety checks refuse to create the task).
- `install.ps1`: makes the folders, writes `queue-config.json` from the example if missing, and registers the
  scheduled task "Lightsmith job queue runner" for the signed-in user (no admin). The task fires every 5 minutes and starts
  the runner if it is not running (`start-hidden.vbs`, so no window flashes). It runs only while the user is signed in.
- `uninstall.ps1`: removes the task and stops the runner. Keeps the folder and results.
- `test.ps1`: runs the runner on a throwaway queue with a fake lock file and checks it. Cleans up after. GitHub runs it on Windows for every change to this folder (`.github/workflows/job-queue.yml`).
