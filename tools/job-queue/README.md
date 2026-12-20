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
| `go` | The owner's go: `by`, `at` (a time with its offset, not in the future) and an optional `note`. Required. Given once, when the job is first queued: a re-queue copies the same stamp and never needs a new go. |
| `queued_at` | Optional. When it was entered; defaults to the file's time. Order is oldest first. |

The job gets `NPC_QUEUE_JOB=<id>` in its environment.

## What the runner does

- Every 10 seconds: checks running jobs (finished, past `max_minutes`, or cancelled), then goes through waiting jobs
  bumped first, then oldest first, and starts each one that fits:
  - GPU job: no other GPU job running, and the old lock file (`bob-test-lock.txt` beside the queue folder, or `lock_path`) does not exist. It then creates
    that file itself (`queue-runner (job ..., thread ...), step: ..., started ...`) and deletes it when the job ends.
    Anything outside the queue keeps using the lock file the old way, and the runner waits for it.
  - RAM: `ram_gb` fits in free RAM, and all running jobs' `ram_gb` together fit in total RAM, keeping 3 GB free (the floor). RAM means Available RAM, the Task Manager figure.
  - Disk: `disk_gb` plus what running jobs on the same drive asked for fits, keeping 10 GB free.
  - CPU jobs run beside a GPU job when they fit.
- Each job runs inside a Windows job object: when it ends, is stopped, or the runner itself dies, every process it
  started is killed. Waiting jobs are only files, so nothing can kill them.
- Refuses (moves to `rejected\` with the reason) a job with a missing field, no go stamp, a missing `workdir`, or a
  command or folder that names a path in `refuse_paths` (in `queue-config.json`).

## Panel

`panel.ps1` serves a page at http://127.0.0.1:8791 on the desktop (this PC only; `panel_port` in `queue-config.json`). The
runner starts it. Top to bottom:

- Header: the queue state (running, paused by whom and when, or runner not running) and Pause/Resume. Pause stops new
  jobs from starting; running jobs carry on. A pause from the panel is recorded as `owner_name` from the config.
- At a glance: GPU busy, graphics memory, RAM and disk, each with a bar; RAM and disk bars mark the floor the queue
  keeps free. GPU, graphics memory and RAM carry a 10-minute line chart (kept by the page itself while it is open).
- Running (time used against the estimate and the limit, with Stop) and Queued (position, and why each job waits).
- Using the GPU or the most RAM: the GPU lock holder (Release) and the biggest processes, queued or not, with Stop
  (ends that process and everything it started; Windows' own processes and the runner are refused). Six shown, the rest
  on "Show all".
- Finished: a strip with one block per finished job (red for failed or stopped), then a list five to a page, with
  tabs for All, Failed, and Refused or cancelled.
- Click any job for its card: state, the actions it allows (stop, move to front, cancel, copy command), its input
  (command, folder, needs, time, go, why it waits) and its output, live while it runs.

Anything that ends work (Stop, Cancel, Release lock) takes two presses. The page reads `panel.html` on every visit, so
a new page shows on reload; changes to `panel.ps1` need the panel process restarted (the runner starts it again).

Pause by hand: write `paused` in the queue folder as `{"by": "...", "at": "...", "from": "..."}`. Delete it to resume.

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
| `queue-config.json` | `lock_path`, `reserve_ram_gb`, `reserve_disk_gb`, `refuse_paths`, `keep_done`, `owner_name`, `panel_port`. |

Times are the desktop's local time with their offset.

## Install, remove, test

- `Install job queue.cmd`: double-click to run install.ps1 (the owner runs this; agent safety checks refuse to create the task).
- `install.ps1`: makes the folders, writes `queue-config.json` from the example if missing, and registers the
  scheduled task "Lightsmith job queue runner" for the signed-in user (no admin). The task fires every 5 minutes and starts
  the runner if it is not running (`start-hidden.vbs`, so no window flashes). It runs only while the user is signed in.
- `uninstall.ps1`: removes the task and stops the runner. Keeps the folder and results.
- `test.ps1`: runs the runner on a throwaway queue with a fake lock file and checks it (32 checks). Cleans up after.
