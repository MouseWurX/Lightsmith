# Lightsmith job queue runner. The only thing that starts queued jobs.
#
# Reads job files from <QueueDir>\jobs, starts the oldest one whose needs fit right now (GPU lock, RAM, disk),
# runs it with its whole process tree inside a Windows job object, stops it at its longest run time, cleans up its
# processes, and writes status.json and status.txt. See README.md beside this file.
#
# Windows PowerShell 5.1 (built into Windows). No admin rights needed.
#
#   runner.ps1                      run forever (what the scheduled task does)
#   runner.ps1 -Once                one pass: start what fits, then wait for what it started, then exit (tests)
#   runner.ps1 -QueueDir D:\q       use another queue folder (tests)

param(
    [string]$QueueDir = $PSScriptRoot,
    [switch]$Once,
    [int]$PollSeconds = 10,
    [string]$IdleFile = ''          # tests: a file with the seconds since the last mouse or keyboard use, instead of asking Windows
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2

# ---------------------------------------------------------------------------------------------------- settings

$cfg = @{
    lock_path       = (Join-Path (Split-Path -Parent $QueueDir) 'bob-test-lock.txt')   # the old shared lock file, beside the queue folder
    reserve_ram_gb  = 3      # Available RAM left free for Windows and the desktop (the floor)
    reserve_disk_gb = 10     # left free on every drive a job writes to
    refuse_paths    = @()    # jobs whose command or folder mention one of these are refused
    require_project_after = ''   # jobs entered before this time may leave out project (an upgrade aid)
    time_zone       = ''     # Windows zone id for times in logs and status, normally left empty
    keep_done       = 50     # finished jobs listed in the status file
    # Gaming: while one of these programs runs, the queue pauses itself, stops running GPU jobs (and jobs that need
    # game_stop_ram_gb or more RAM) and puts them back at the front, and resumes game_close_seconds after the last one closes.
    game_processes  = @('StarCitizen', 'RSI Launcher')   # process names, without .exe; empty turns it off
    game_close_seconds = 60  # how long the game must stay closed before the queue resumes (the launcher restarts itself)
    game_stop_ram_gb = 8     # running jobs needing this much RAM are stopped too, GPU or not
    # Jobs with "away_only": run only after nobody has used the PC for this long, and stopped within a second or two of use.
    away_quiet_minutes = 15
    announce        = $true  # write this folder's path to %LOCALAPPDATA%\Lightsmith\job-queue.txt, where the app finds the queue
    game_hook       = ''     # optional command run with "pause" when a game opens and "resume" when it closes (a sandbox VM's save)
}
$cfgFile = Join-Path $QueueDir 'queue-config.json'
if (Test-Path -LiteralPath $cfgFile) {
    $over = Get-Content -LiteralPath $cfgFile -Raw | ConvertFrom-Json
    foreach ($p in $over.PSObject.Properties) { $cfg[$p.Name] = $p.Value }
}

$dirs = @{}
foreach ($d in 'jobs', 'running', 'done', 'failed', 'rejected', 'cancel', 'bump', 'logs') {
    $dirs[$d] = Join-Path $QueueDir $d
    New-Item -ItemType Directory -Force -Path $dirs[$d] | Out-Null
}
$runnerLog = Join-Path $dirs.logs 'runner.log'
$myTag = 'queue-runner'

# Times in the zone named in queue-config.json (time_zone, a Windows zone id), else the PC's own zone.
$tz = [TimeZoneInfo]::Local
if ($cfg.ContainsKey('time_zone') -and $cfg.time_zone) { $tz = [TimeZoneInfo]::FindSystemTimeZoneById([string]$cfg.time_zone) }
function Now { [TimeZoneInfo]::ConvertTime([DateTimeOffset]::UtcNow, $tz) }
function Stamp([DateTimeOffset]$t) { [TimeZoneInfo]::ConvertTime($t, $tz).ToString('yyyy-MM-dd HH:mm:ss zzz') }
# Appends to a file, retrying while a dying process still holds it open. Never throws: a log line is not worth the runner.
function Append([string]$path, [string]$text) {
    for ($i = 0; $i -lt 20; $i++) {
        try { [System.IO.File]::AppendAllText($path, $text + "`r`n", [System.Text.Encoding]::UTF8); return } catch { Start-Sleep -Milliseconds 250 }
    }
}
function Log([string]$msg) {
    $line = "$(Stamp (Now))  $msg"
    Append $runnerLog $line
}

# One runner at a time, whatever starts it.
# The mutex name carries the queue folder, so a test queue never blocks the real one.
$qkey = [BitConverter]::ToString([System.Security.Cryptography.SHA1]::Create().ComputeHash([System.Text.Encoding]::UTF8.GetBytes((Resolve-Path -LiteralPath $QueueDir).Path.ToLowerInvariant()))).Replace('-', '').Substring(0, 12)
$mutex = New-Object System.Threading.Mutex($false, "Global\npc-job-queue-runner-$qkey")
try { if (-not $mutex.WaitOne(0)) { exit 0 } } catch [System.Threading.AbandonedMutexException] { }

# ---------------------------------------------------------------------------------------------------- job object

# A Windows job object holds a job's whole process tree. Closing it (or the runner dying) kills every process in it,
# so nothing a job started is left behind.
if (-not ('NpcQueue.JobObject' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace NpcQueue {
public static class JobObject {
    [StructLayout(LayoutKind.Sequential)]
    struct BASIC { public long a; public long b; public uint LimitFlags; public UIntPtr c; public UIntPtr d; public uint e; public UIntPtr f; public uint g; public uint h; }
    [StructLayout(LayoutKind.Sequential)]
    struct IO { public ulong a; public ulong b; public ulong c; public ulong d; public ulong e; public ulong f; }
    [StructLayout(LayoutKind.Sequential)]
    struct EXT { public BASIC Basic; public IO Io; public UIntPtr p; public UIntPtr q; public UIntPtr r; public UIntPtr s; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr CreateJobObject(IntPtr a, string name);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool SetInformationJobObject(IntPtr job, int cls, ref EXT info, uint len);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool AssignProcessToJobObject(IntPtr job, IntPtr proc);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool TerminateJobObject(IntPtr job, uint code);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool CloseHandle(IntPtr h);
    public static IntPtr Create() {
        IntPtr job = CreateJobObject(IntPtr.Zero, null);
        if (job == IntPtr.Zero) throw new Exception("CreateJobObject failed: " + Marshal.GetLastWin32Error());
        EXT info = new EXT();
        info.Basic.LimitFlags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        if (!SetInformationJobObject(job, 9, ref info, (uint)Marshal.SizeOf(typeof(EXT))))
            throw new Exception("SetInformationJobObject failed: " + Marshal.GetLastWin32Error());
        return job;
    }
    public static bool Add(IntPtr job, IntPtr proc) { return AssignProcessToJobObject(job, proc); }
    public static void Kill(IntPtr job) { TerminateJobObject(job, 1); }
    public static void Close(IntPtr job) { CloseHandle(job); }
}
}
'@
}

# ---------------------------------------------------------------------------------------------------- reading jobs

function Get-Prop($obj, [string]$name, $default) {
    if ($null -eq $obj) { return $default }
    $p = $obj.PSObject.Properties[$name]
    if ($null -eq $p -or $null -eq $p.Value -or "$($p.Value)" -eq '') { return $default }
    return $p.Value
}

# Returns a job hashtable, or throws with the reason it is refused.
function Read-Job([System.IO.FileInfo]$file) {
    $raw = Get-Content -LiteralPath $file.FullName -Raw -Encoding UTF8
    $j = $raw | ConvertFrom-Json
    $job = @{
        id          = $file.BaseName
        file        = $file.FullName
        name        = [string](Get-Prop $j 'name' '')
        project     = [string](Get-Prop $j 'project' '')
        thread      = [string](Get-Prop $j 'thread' '')
        queued_by   = [string](Get-Prop $j 'queued_by' '')
        command     = [string](Get-Prop $j 'command' '')
        workdir     = [string](Get-Prop $j 'workdir' $QueueDir)
        gpu         = [bool](Get-Prop $j 'gpu' $false)
        ram_gb      = [double](Get-Prop $j 'ram_gb' -1)
        disk_gb     = [double](Get-Prop $j 'disk_gb' -1)
        max_minutes = [double](Get-Prop $j 'max_minutes' -1)
        est_minutes = [double](Get-Prop $j 'est_minutes' 0)
        heartbeat_minutes = [double](Get-Prop $j 'heartbeat_minutes' 0)
        game        = [string](Get-Prop $j 'game' '')   # "keep": stays running while a game runs (its clock waits), e.g. a VM the game hook saves
        away        = ((Get-Prop $j 'away_only' $false) -eq $true)   # runs only while nobody uses the PC; every other job goes first
        not_before  = $null    # the scheduled start
        until       = $null    # the scheduled end: stopped then, not re-queued
        bumped      = $false
        go_by       = [string](Get-Prop (Get-Prop $j 'go' $null) 'by' '')
        go_at       = [string](Get-Prop (Get-Prop $j 'go' $null) 'at' '')
        queued_at   = [DateTimeOffset]$file.LastWriteTime
        raw         = $j
    }
    $qa = [string](Get-Prop $j 'queued_at' '')
    $t = [DateTimeOffset]::MinValue
    if ($qa -and [DateTimeOffset]::TryParse($qa, [ref]$t)) { $job.queued_at = $t }

    foreach ($k in 'not_before', 'until') {
        $v = [string](Get-Prop $j $k '')
        $w = [DateTimeOffset]::MinValue
        if ($v) { if ([DateTimeOffset]::TryParse($v, [ref]$w)) { $job[$k] = $w } else { throw "$k is not a time: $v" } }
    }
    if ($job.not_before -and $job.until -and $job.until -le $job.not_before) { throw 'until is not after not_before' }
    if (-not $job.name) { throw 'no name' }
    if (-not $job.command) { throw 'no command' }
    if (-not $job.project -and $job.thread -match '^\s*(.+?)\s+/\s+(.+)$') { $job.project = $Matches[1]; $job.thread = $Matches[2] }   # "Project / thread"
    if (-not $job.project -and $cfg.require_project_after) {
        # Jobs entered before project became required keep running, marked as such.
        $cut = [DateTimeOffset]::Parse([string]$cfg.require_project_after)
        if ($job.queued_at -lt $cut) { $job.project = 'not given (entered before project was required)' }
    }
    if (-not $job.project) { throw 'no project (which project owns this job)' }
    if (-not $job.thread) { throw 'no thread (which thread owns this job)' }
    if ($job.ram_gb -lt 0) { throw 'no ram_gb (RAM it needs, in GB)' }
    if ($job.disk_gb -lt 0) { throw 'no disk_gb (free disk it needs, in GB)' }
    if ($job.max_minutes -le 0) { throw 'no max_minutes (its longest run time)' }
    if (-not $job.go_by -or -not $job.go_at) { throw 'no go stamp (go.by and go.at)' }
    $goAt = [DateTimeOffset]::MinValue
    if (-not [DateTimeOffset]::TryParse($job.go_at, [ref]$goAt)) { throw "go.at is not a time: $($job.go_at)" }
    if ($goAt -gt (Now).AddMinutes(5)) { throw "go.at is in the future: $($job.go_at)" }
    if (-not (Test-Path -LiteralPath $job.workdir -PathType Container)) { throw "workdir does not exist: $($job.workdir)" }
    foreach ($bad in @($cfg.refuse_paths)) {
        if ($bad -and (($job.command -like "*$bad*") -or ($job.workdir -like "*$bad*"))) { throw "touches a refused path: $bad" }
    }
    return $job
}

function Save-Result($job, [string]$folder, [hashtable]$extra) {
    $out = [ordered]@{}
    foreach ($p in $job.raw.PSObject.Properties) { $out[$p.Name] = $p.Value }
    $out['id'] = $job.id
    foreach ($k in $extra.Keys) { $out[$k] = $extra[$k] }
    $dest = Join-Path $dirs[$folder] ($job.id + '.json')
    ($out | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $dest -Encoding UTF8
}

# ---------------------------------------------------------------------------------------------------- machine state

# Available RAM (free plus standby cache, what Task Manager calls Available), not Windows' bare "free" figure,
# which leaves out the cache and reads near zero on a busy machine.
Add-Type -AssemblyName Microsoft.VisualBasic
$ci = New-Object Microsoft.VisualBasic.Devices.ComputerInfo
function Free-RamGb { return [math]::Round($ci.AvailablePhysicalMemory / 1GB, 1) }
function Total-RamGb { return [math]::Round($ci.TotalPhysicalMemory / 1GB, 1) }
function Drive-Of([string]$path) { return ([System.IO.Path]::GetPathRoot((Resolve-Path -LiteralPath $path).Path)).TrimEnd('\') }
function Free-DiskGb([string]$drive) {
    $d = Get-CimInstance Win32_LogicalDisk -Filter "DeviceID='$drive'"
    if ($null -eq $d) { return 0 }
    return [math]::Round($d.FreeSpace / 1GB, 1)
}

# The GPU lock: the old lock file. Taken by creating it, so two writers can never both hold it.
# Paused when a file named "paused" exists. It says who paused and when ({"by":..., "at":..., "from":...}).
function Pause-Info {
    $p = Join-Path $QueueDir 'paused'
    if (-not (Test-Path -LiteralPath $p)) {
        if ($script:game) { return [ordered]@{ by = "gaming ($($script:game.name) is running)"; at = (Stamp $script:game.since); from = 'game watch: GPU jobs stopped and re-queued at the front; resumes when the game closes' } }
        return $null
    }
    try { $o = Get-Content -LiteralPath $p -Raw | ConvertFrom-Json; return [ordered]@{ by = [string](Get-Prop $o 'by' 'unknown'); at = [string](Get-Prop $o 'at' ''); from = [string](Get-Prop $o 'from' '') } }
    catch { return [ordered]@{ by = 'unknown'; at = ''; from = '' } }
}

function Lock-Holder {
    if (-not (Test-Path -LiteralPath $cfg.lock_path)) { return $null }
    try { return ((Get-Content -LiteralPath $cfg.lock_path -Raw) -replace '\s+', ' ').Trim() } catch { return 'unreadable' }
}
function Take-Lock($job) {
    try {
        $fs = [System.IO.File]::Open($cfg.lock_path, [System.IO.FileMode]::CreateNew, [System.IO.FileAccess]::Write)
    } catch { return $false }
    $text = "$myTag (job $($job.name), project $($job.project), thread $($job.thread)), step: running queued job $($job.id), started $(Stamp (Now))"
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($text)
    $fs.Write($bytes, 0, $bytes.Length); $fs.Close()
    return $true
}
function Free-Lock {
    $h = Lock-Holder
    if ($h -and $h.StartsWith($myTag)) { Remove-Item -LiteralPath $cfg.lock_path -Force -ErrorAction SilentlyContinue }
}
# A GPU lock this runner wrote is stale whenever none of its GPU jobs is running (a job that ended while the runner
# was busy, or a lock left by an earlier runner). Free it then. A lock someone else wrote is never touched.
function Free-StaleLock {
    $h = Lock-Holder
    if (-not $h -or -not $h.StartsWith($myTag)) { return }
    foreach ($r in $running.Values) { if ($r.job.gpu) { return } }
    Log "freed a stale GPU lock this runner wrote: $h"
    Free-Lock
}

# Whether someone is using the PC: '' when nobody has for away_quiet_minutes, else why not. Windows keeps the time of the
# last mouse or keyboard use; a program in full screen (a game played with a controller, a film) counts as use too.
# Only answers for the signed-in session the runner is in, which is where the scheduled task runs it.
if (-not ('NpcQueue.Input' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace NpcQueue {
public static class Input {
    [StructLayout(LayoutKind.Sequential)]
    struct LASTINPUTINFO { public uint cbSize; public uint dwTime; }
    [DllImport("user32.dll")]
    static extern bool GetLastInputInfo(ref LASTINPUTINFO i);
    [DllImport("kernel32.dll")]
    static extern uint GetTickCount();
    [DllImport("shell32.dll")]
    static extern int SHQueryUserNotificationState(out int state);
    // Seconds since the last use, or -1 when Windows doesn't say. uint arithmetic, so the 49-day wrap is right.
    public static double IdleSeconds() {
        LASTINPUTINFO i = new LASTINPUTINFO();
        i.cbSize = (uint)Marshal.SizeOf(typeof(LASTINPUTINFO));
        if (!GetLastInputInfo(ref i)) return -1;
        return unchecked(GetTickCount() - i.dwTime) / 1000.0;
    }
    // 2 a full-screen program, 3 a full-screen Direct3D program, 4 presentation mode.
    public static bool FullScreen() {
        int s;
        return SHQueryUserNotificationState(out s) == 0 && s >= 2 && s <= 4;
    }
}
}
'@
}
function In-Use {
    if ($IdleFile) { $idle = [double](Get-Content -LiteralPath $IdleFile -Raw); $full = $false }
    else { $idle = [NpcQueue.Input]::IdleSeconds(); $full = [NpcQueue.Input]::FullScreen() }
    if ($idle -lt 0) { return "Windows doesn't say when the PC was last used" }
    if ($full) { return 'a program is in full screen' }
    $quiet = [double]$cfg.away_quiet_minutes
    if ($idle -lt $quiet * 60) { return "the PC was used $([math]::Floor($idle / 60)) min ago (starts after $quiet quiet min)" }
    return ''
}
function Check-Away {
    $ids = @($running.Keys | Where-Object { $running[$_].job.away })
    if (-not $ids.Count) { return }
    $why = In-Use
    if (-not $why) { return }
    foreach ($id in $ids) { try { Requeue-Job $id 'the PC is in use' 'away_stops' } catch { Log "away stop error on $($id): $($_.Exception.Message)" } }
}

# Gaming: worked out from the programs running at every pass, never from a remembered flag, so a launcher that
# closes and reopens (or a runner restart mid-game) can't leave the queue thinking it is already paused.
$script:game = $null       # @{ name; since } while a game program runs
$script:gameGone = $null   # when the game programs were last seen gone, while waiting game_close_seconds to resume
function Game-Running {
    $names = @($cfg.game_processes | Where-Object { $_ })
    if (-not $names.Count) { return $null }
    $p = @(Get-Process -Name $names -ErrorAction SilentlyContinue | Select-Object -First 1)
    if ($p.Count) { return $p[0].ProcessName }
    return $null
}
function Run-GameHook([string]$what) {
    if (-not $cfg.game_hook) { return }
    $hookLog = Join-Path $dirs.logs 'game-hook.log'
    Append $hookLog "== $(Stamp (Now)) $what"
    try {
        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = "$env:SystemRoot\System32\cmd.exe"
        $psi.Arguments = '/d /s /c "' + [string]$cfg.game_hook + ' ' + $what + ' >> "' + $hookLog + '" 2>&1"'
        $psi.UseShellExecute = $false
        $psi.CreateNoWindow = $true
        $h = [System.Diagnostics.Process]::Start($psi)
        if (-not $h.WaitForExit(180000)) { Log "game hook ($what) still running after 3 min; left running"; return }
        Log "game hook ($what) exit code $($h.ExitCode)"
    } catch { Log "game hook ($what) failed: $($_.Exception.Message)" }
}
function Check-Game {
    $name = Game-Running
    if ($name) {
        $script:gameGone = $null
        if (-not $script:game) {
            $script:game = @{ name = $name; since = (Now) }
            Log "game open ($name): queue paused, GPU and big-RAM jobs stopped and re-queued at the front"
            Run-GameHook 'pause'
        }
        # Every pass, not only the first: a job that started in the same second as the game goes too.
        foreach ($id in @($running.Keys)) {
            $r = $running[$id]; $j = $r.job
            if ($j.away -or ($j.game -ne 'keep' -and ($j.gpu -or ($j.ram_gb -ge [double]$cfg.game_stop_ram_gb)))) { try { Requeue-Job $id "$name opened" 'game_stops' } catch { Log "game stop error on $($id): $($_.Exception.Message)" } }
            elseif (-not $r.gameSince) { $r.gameSince = Now }   # jobs left running: their clock and heartbeat wait for the game
        }
        return
    }
    if (-not $script:game) { return }
    if (-not $script:gameGone) { $script:gameGone = Now; return }
    if (((Now) - $script:gameGone).TotalSeconds -lt [double]$cfg.game_close_seconds) { return }
    Log "game closed ($($script:game.name), open since $(Stamp $script:game.since)): queue resumed"
    $script:game = $null; $script:gameGone = $null
    foreach ($r in $running.Values) {
        if ($r.gameSince) {
            $r.gamePaused += ((Now) - $r.gameSince).TotalMinutes; $r.gameSince = $null
            try { [System.IO.File]::WriteAllText($r.beat, (Stamp (Now))) } catch { }   # a fresh heartbeat, so it isn't stopped for the game's silence
        }
    }
    Run-GameHook 'resume'
}

# ---------------------------------------------------------------------------------------------------- running jobs

$running = @{}     # id -> @{ job; proc; handle; started; log; drive }
$recent = New-Object System.Collections.ArrayList   # finished jobs for the status file

function Start-QueuedJob($job) {
    $log = Join-Path $dirs.logs ($job.id + '.log')
    $moved = Join-Path $dirs.running ($job.id + '.json')
    Move-Item -LiteralPath $job.file -Destination $moved -Force
    $job.file = $moved

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = "$env:SystemRoot\System32\cmd.exe"
    # The command goes in its own batch file, so its own redirects (> file) work and the log takes the rest.
    $bat = Join-Path $dirs.logs ($job.id + '.cmd')
    [System.IO.File]::WriteAllText($bat, "@echo off`r`n" + $job.command + "`r`n", (New-Object System.Text.UTF8Encoding($false)))
    $psi.Arguments = '/d /s /c ""' + $bat + '" >> "' + $log + '" 2>&1"'
    $psi.WorkingDirectory = $job.workdir
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.EnvironmentVariables['NPC_QUEUE_JOB'] = $job.id
    # Heartbeat: the job touches this file at least every heartbeat_minutes, or the runner stops it.
    $beat = Join-Path $dirs.logs ($job.id + '.heartbeat')
    [System.IO.File]::WriteAllText($beat, (Stamp (Now)))
    $psi.EnvironmentVariables['NPC_QUEUE_HEARTBEAT'] = $beat
    Append $log "== $(Stamp (Now)) start: $($job.command)"

    $handle = [NpcQueue.JobObject]::Create()
    $proc = [System.Diagnostics.Process]::Start($psi)
    if (-not [NpcQueue.JobObject]::Add($handle, $proc.Handle)) { Log "warning: $($job.id) could not join its job object; tree kill fallback only" }

    $running[$job.id] = @{ job = $job; proc = $proc; handle = $handle; started = (Now); log = $log; drive = (Drive-Of $job.workdir); beat = $beat; gameSince = $null; gamePaused = 0.0 }
    Remove-Item -LiteralPath (Join-Path $dirs.bump $job.id) -Force -ErrorAction SilentlyContinue
    Log "start $($job.id) ($($job.name), project $($job.project), thread $($job.thread), entered $(Stamp $job.queued_at), gpu $($job.gpu), ram $($job.ram_gb) GB, disk $($job.disk_gb) GB, max $($job.max_minutes) min, go by $($job.go_by) at $($job.go_at))"
}

function Stop-Tree($r) {
    [NpcQueue.JobObject]::Kill($r.handle)
    if (-not $r.proc.HasExited) { & taskkill.exe /T /F /PID $r.proc.Id 2>&1 | Out-Null }
    try { [void]$r.proc.WaitForExit(10000) } catch { }
}

function Finish-Job([string]$id, [string]$why) {
    $r = $running[$id]
    $job = $r.job
    try {
        Stop-Tree $r                      # whatever the job left running goes too
        $ended = Now
        $code = $null
        if ($r.proc.HasExited) { $code = $r.proc.ExitCode }
        $mins = [math]::Round(($ended - $r.started).TotalMinutes, 1)
        $ok = ($why -eq 'exited') -and ($code -eq 0)
        $result = 'ok'
        if (-not $ok) { if ($why -eq 'exited') { $result = "exit code $code" } else { $result = $why } }
        Append $r.log "== $(Stamp $ended) end: $result after $mins min"
        $folder = 'done'; if (-not $ok -and $why -ne 'its hours are over') { $folder = 'failed' }
        Save-Result $job $folder @{ entered = (Stamp $job.queued_at); result = $result; exit_code = $code; started = (Stamp $r.started); ended = (Stamp $ended); minutes = $mins; log = $r.log }
        Remove-Item -LiteralPath $job.file -Force -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $r.beat -Force -ErrorAction SilentlyContinue
        [void]$recent.Insert(0, [ordered]@{ id = $id; name = $job.name; project = $job.project; thread = $job.thread; result = $result; started = (Stamp $r.started); ended = (Stamp $ended); minutes = $mins })
        while ($recent.Count -gt $cfg.keep_done) { $recent.RemoveAt($recent.Count - 1) }
        Log "end $id ($($job.name)): $result after $mins min"
    } finally {
        # Whatever went wrong above, the job's processes, the lock and the slot are released.
        try { [NpcQueue.JobObject]::Kill($r.handle); [NpcQueue.JobObject]::Close($r.handle) } catch { }
        if ($job.gpu) { Free-Lock }
        $running.Remove($id)
    }
}

# Stops a running job for now and puts it back in the queue with the same go, its place kept. A job stopped by a game
# goes to the front; an away_only job stays behind every other job. $counter counts the stops in the job file.
function Requeue-Job([string]$id, [string]$why, [string]$counter) {
    $r = $running[$id]
    $job = $r.job
    try {
        $t0 = Get-Date
        Stop-Tree $r
        $ms = [math]::Round(((Get-Date) - $t0).TotalMilliseconds)
        $mins = [math]::Round(((Now) - $r.started).TotalMinutes, 1)
        Append $r.log "== $(Stamp (Now)) stopped after $mins min: $why; back in the queue, starts again later"
        $o = $job.raw
        $n = [int](Get-Prop $o $counter 0) + 1
        $o | Add-Member -NotePropertyName $counter -NotePropertyValue $n -Force
        $o | Add-Member -NotePropertyName queued_at -NotePropertyValue $job.queued_at.ToString('o') -Force
        $dest = Join-Path $dirs.jobs ($id + '.json')
        ($o | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $dest -Encoding UTF8
        (Get-Item -LiteralPath $dest).LastWriteTime = (Get-Date).AddSeconds(-10)
        if (-not $job.away) { New-Item -ItemType File -Force -Path (Join-Path $dirs.bump $id) | Out-Null }
        Remove-Item -LiteralPath $job.file -Force -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $r.beat -Force -ErrorAction SilentlyContinue
        Log "stopped in $ms ms and re-queued ($why; ran $mins min, $counter $n): $id ($($job.name))"
    } finally {
        try { [NpcQueue.JobObject]::Kill($r.handle); [NpcQueue.JobObject]::Close($r.handle) } catch { }
        if ($job.gpu) { Free-Lock }
        $running.Remove($id)
    }
}

function Check-Running {
    foreach ($id in @($running.Keys)) {
        try { Check-One $id } catch { Log "check error on $($id): $($_.Exception.Message)" }
    }
}
function Check-One([string]$id) {
    $r = $running[$id]
    if ($r.proc.HasExited) { Finish-Job $id 'exited'; return }
    if ($r.job.until -and (Now) -ge $r.job.until) { Finish-Job $id 'its hours are over'; return }
    # Time spent paused for a game doesn't count against the job's longest run time or its heartbeat.
    $ran = ((Now) - $r.started).TotalMinutes - $r.gamePaused
    if ($r.gameSince) { $ran -= ((Now) - $r.gameSince).TotalMinutes }
    if ($ran -gt $r.job.max_minutes) { Finish-Job $id "stopped at its longest run time ($($r.job.max_minutes) min, not counting gaming pauses)"; return }
    if ($r.job.heartbeat_minutes -gt 0 -and -not $r.gameSince) {
        $last = [DateTimeOffset](Get-Item -LiteralPath $r.beat).LastWriteTime
        if (((Now) - $last).TotalMinutes -gt $r.job.heartbeat_minutes) { Finish-Job $id "stopped: no heartbeat for $($r.job.heartbeat_minutes) min"; return }
    }
    if (Test-Path -LiteralPath (Join-Path $dirs.cancel $id)) {
        Remove-Item -LiteralPath (Join-Path $dirs.cancel $id) -Force
        Finish-Job $id 'cancelled'
    }
}

# ---------------------------------------------------------------------------------------------------- one pass

# Why a job can't start right now, or '' when it fits.
function Why-Not($job) {
    if ($job.not_before -and (Now) -lt $job.not_before) { return "scheduled for $(Stamp $job.not_before)" }
    if ($job.away) {
        $use = In-Use
        if ($use) { return "waits until nobody uses the PC: $use" }
    }
    if ($job.gpu) {
        foreach ($r in $running.Values) { if ($r.job.gpu) { return "waiting for the GPU (running $($r.job.name))" } }
        $h = Lock-Holder
        if ($h) { return "waiting for the GPU lock: $h" }
    }
    $usedRam = 0; foreach ($r in $running.Values) { $usedRam += $r.job.ram_gb }
    $free = Free-RamGb
    if ($job.ram_gb -gt ($free - $cfg.reserve_ram_gb)) { return "needs $($job.ram_gb) GB RAM, $free GB free (keeps $($cfg.reserve_ram_gb) GB)" }
    if (($usedRam + $job.ram_gb) -gt ((Total-RamGb) - $cfg.reserve_ram_gb)) { return "needs $($job.ram_gb) GB RAM, running jobs have $usedRam GB" }
    $drive = Drive-Of $job.workdir
    $usedDisk = 0; foreach ($r in $running.Values) { if ($r.drive -eq $drive) { $usedDisk += $r.job.disk_gb } }
    $disk = Free-DiskGb $drive
    if (($job.disk_gb + $usedDisk + $cfg.reserve_disk_gb) -gt $disk) { return "needs $($job.disk_gb) GB on $drive, $disk GB free (running jobs may use $usedDisk GB, keeps $($cfg.reserve_disk_gb) GB)" }
    return ''
}

$waitingWhy = @{}

# Stops the running away_only jobs when that lets another job start (the card, or enough RAM). True when it stopped any.
# At most once in half an hour for each waiting job: an away_only job may give back less RAM than it asked for.
$roomMade = @{}
function Make-Room($job) {
    if ($job.not_before -and (Now) -lt $job.not_before) { return $false }
    $away = @($running.Values | Where-Object { $_.job.away })
    if (-not $away.Count) { return $false }
    if ($job.gpu -and @($running.Values | Where-Object { $_.job.gpu -and -not $_.job.away }).Count) { return $false }
    if ($roomMade[$job.id] -and ((Now) - $roomMade[$job.id]).TotalMinutes -lt 30) { return $false }
    $back = 0; foreach ($r in $away) { $back += $r.job.ram_gb }
    if ($job.ram_gb -gt ((Free-RamGb) + $back - $cfg.reserve_ram_gb)) { return $false }
    $roomMade[$job.id] = Now
    foreach ($r in $away) { Requeue-Job $r.job.id "$($job.name) goes first" 'away_stops' }
    return $true
}

function Pass {
    try { Check-Game } catch { Log "game check error: $($_.Exception.Message)" }
    Check-Away
    Check-Running
    Free-StaleLock
    $waitingWhy.Clear()
    $jobs = @()
    foreach ($f in @(Get-ChildItem -LiteralPath $dirs.jobs -Filter '*.json' -File)) {
        if (((Now) - [DateTimeOffset]$f.LastWriteTime).TotalSeconds -lt 3) { continue }   # may still be being written
        $cancel = Join-Path $dirs.cancel $f.BaseName
        if (Test-Path -LiteralPath $cancel) {
            Move-Item -LiteralPath $f.FullName -Destination (Join-Path $dirs.rejected $f.Name) -Force
            Remove-Item -LiteralPath $cancel -Force
            Log "cancelled before start: $($f.BaseName)"
            continue
        }
        try {
            $jb = Read-Job $f
            if ($jb.until -and (Now) -ge $jb.until) {
                Save-Result $jb 'done' @{ result = 'its hours are over'; ended = (Stamp (Now)) }
                Remove-Item -LiteralPath $f.FullName -Force
                Log "its hours are over: $($jb.id)"
                continue
            }
            $jb.bumped = Test-Path -LiteralPath (Join-Path $dirs.bump $f.BaseName); $jobs += , $jb }
        catch {
            $reason = $_.Exception.Message
            $o = [ordered]@{ id = $f.BaseName; refused = $reason; refused_at = (Stamp (Now)); file = (Get-Content -LiteralPath $f.FullName -Raw) }
            ($o | ConvertTo-Json -Depth 4) | Set-Content -LiteralPath (Join-Path $dirs.rejected $f.Name) -Encoding UTF8
            Remove-Item -LiteralPath $f.FullName -Force
            Log "refused $($f.BaseName): $reason"
        }
    }
    # Bumped jobs first, then oldest first. Paused (a file named "paused" in the queue folder): start nothing new.
    $paused = (Test-Path -LiteralPath (Join-Path $QueueDir 'paused')) -or [bool]$script:game
    # An away_only job comes after every other, and stops when one that could use its place is waiting.
    foreach ($job in @($jobs | Sort-Object { $_.away }, { -not $_.bumped }, { $_.queued_at.UtcDateTime }, { $_.id })) {
        if ($paused) { $pi = Pause-Info; $waitingWhy[$job.id] = @{ job = $job; why = "the queue is paused by $($pi.by)" }; continue }
        $why = Why-Not $job
        if ($why -and -not $job.away -and (Make-Room $job)) { $why = Why-Not $job }
        if ($why) { $waitingWhy[$job.id] = @{ job = $job; why = $why }; continue }
        if ($job.gpu -and -not (Take-Lock $job)) { $waitingWhy[$job.id] = @{ job = $job; why = "waiting for the GPU lock: $(Lock-Holder)" }; continue }
        try { Start-QueuedJob $job }
        catch {
            if ($job.gpu) { Free-Lock }
            $reason = "could not start: $($_.Exception.Message)"
            Save-Result $job 'failed' @{ result = $reason; ended = (Stamp (Now)) }
            Remove-Item -LiteralPath $job.file -Force -ErrorAction SilentlyContinue
            Log "failed $($job.id): $reason"
        }
    }
    Write-Status
}

# ---------------------------------------------------------------------------------------------------- status

function Write-Status {
    $now = Now
    $run = @(foreach ($r in $running.Values) {
        [ordered]@{ id = $r.job.id; name = $r.job.name; project = $r.job.project; thread = $r.job.thread; entered = (Stamp $r.job.queued_at); gpu = $r.job.gpu; started = (Stamp $r.started)
            minutes = [math]::Round(($now - $r.started).TotalMinutes, 1); est_minutes = $r.job.est_minutes; max_minutes = $r.job.max_minutes; log = $r.log }
    })
    $next = @(foreach ($w in @($waitingWhy.Values | Sort-Object { $_.job.away }, { -not $_.job.bumped }, { $_.job.queued_at.UtcDateTime }, { $_.job.id })) {
        [ordered]@{ id = $w.job.id; name = $w.job.name; project = $w.job.project; thread = $w.job.thread; gpu = $w.job.gpu; queued = (Stamp $w.job.queued_at); est_minutes = $w.job.est_minutes; bumped = $w.job.bumped; why = $w.why }
    })
    $st = [ordered]@{ updated = (Stamp $now); runner_pid = $PID; paused = (Pause-Info); gpu_lock = (Lock-Holder); free_ram_gb = (Free-RamGb)
        running = $run; next = $next; done = @($recent) }
    $tmp = Join-Path $QueueDir 'status.json.tmp'
    ($st | ConvertTo-Json -Depth 5) | Set-Content -LiteralPath $tmp -Encoding UTF8
    Move-Item -LiteralPath $tmp -Destination (Join-Path $QueueDir 'status.json') -Force

    $lines = New-Object System.Collections.ArrayList
    [void]$lines.Add("job queue, $(Stamp $now)")
    if ($st.paused) {
        if ($script:game -and -not (Test-Path -LiteralPath (Join-Path $QueueDir 'paused'))) { [void]$lines.Add("PAUSED for gaming: $($script:game.name) running since $(Stamp $script:game.since); GPU jobs stopped and re-queued at the front; resumes $($cfg.game_close_seconds) s after it closes") }
        else { [void]$lines.Add("PAUSED by $($st.paused.by) at $($st.paused.at) ($($st.paused.from)): no new jobs start until resumed; running jobs carry on") }
    }
    $gl = Lock-Holder; if (-not $gl) { $gl = 'free' }
    [void]$lines.Add("GPU lock: $gl")
    [void]$lines.Add("Free RAM: $($st.free_ram_gb) GB")
    [void]$lines.Add('')
    [void]$lines.Add("Running ($($run.Count))")
    foreach ($r in $run) { [void]$lines.Add("  $($r.name)  [$($r.project) / $($r.thread)]  started $($r.started), $($r.minutes) min (about $($r.est_minutes), limit $($r.max_minutes))") }
    [void]$lines.Add('')
    [void]$lines.Add("Next ($($next.Count))")
    foreach ($w in $next) { $b = ''; if ($w.bumped) { $b = ' (bumped)' }; [void]$lines.Add("  $($w.name)$b  [$($w.project) / $($w.thread)]  entered $($w.queued), about $($w.est_minutes) min: $($w.why)") }
    [void]$lines.Add('')
    [void]$lines.Add("Done (last $($recent.Count))")
    foreach ($d in $recent) { [void]$lines.Add("  $($d.name)  [$($d.project) / $($d.thread)]  $($d.result), $($d.started) to $($d.ended), $($d.minutes) min") }
    $tmp = Join-Path $QueueDir 'status.txt.tmp'
    $lines | Set-Content -LiteralPath $tmp -Encoding UTF8
    Move-Item -LiteralPath $tmp -Destination (Join-Path $QueueDir 'status.txt') -Force
}

# ---------------------------------------------------------------------------------------------------- panel

# The panel (panel.ps1, a page on 127.0.0.1) runs beside the runner. Started here when it isn't running.
function Ensure-Panel {
    $panel = Join-Path $PSScriptRoot 'panel.ps1'
    if (-not (Test-Path -LiteralPath $panel)) { return }
    $m = $null
    if ([System.Threading.Mutex]::TryOpenExisting("Global\npc-job-queue-panel-$qkey", [ref]$m)) { $m.Dispose(); return }
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe"
    $psi.Arguments = '-NoProfile -ExecutionPolicy Bypass -File "' + $panel + '" -QueueDir "' + $QueueDir + '"'
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    [void][System.Diagnostics.Process]::Start($psi)
    Log 'panel started'
}

# ---------------------------------------------------------------------------------------------------- start up

# Jobs left in running\ by a runner that stopped: their processes died with its job objects. They go back to the
# front of the queue with the same go (a re-queue never needs a new go), at most twice; then they are marked failed.
foreach ($f in @(Get-ChildItem -LiteralPath $dirs.running -Filter '*.json' -File)) {
    try {
        $o = Get-Content -LiteralPath $f.FullName -Raw | ConvertFrom-Json
        $n = [int](Get-Prop $o 'restarts' 0) + 1
        if ($n -le 2) {
            $o | Add-Member -NotePropertyName restarts -NotePropertyValue $n -Force
            ($o | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath (Join-Path $dirs.jobs $f.Name) -Encoding UTF8
            (Get-Item -LiteralPath (Join-Path $dirs.jobs $f.Name)).LastWriteTime = (Get-Date).AddSeconds(-10)
            New-Item -ItemType File -Force -Path (Join-Path $dirs.bump $f.BaseName) | Out-Null
            Remove-Item -LiteralPath $f.FullName -Force
            Log "re-queued at the front after a runner restart (restart $n): $($f.BaseName)"
            continue
        }
    } catch { }
    try { $job = Read-Job $f } catch { $job = @{ id = $f.BaseName; file = $f.FullName; gpu = $false; raw = (Get-Content -LiteralPath $f.FullName -Raw | ConvertFrom-Json) } }
    Save-Result $job 'failed' @{ result = 'stopped: the runner restarted while it ran (twice; not re-queued again)'; ended = (Stamp (Now)) }
    Remove-Item -LiteralPath $f.FullName -Force
    Log "marked failed after runner restarts: $($f.BaseName)"
}
# A GPU lock the runner wrote is stale once no runner job is running.
Free-Lock
# Recent results for the status file.
foreach ($f in @(Get-ChildItem -LiteralPath $dirs.done, $dirs.failed -Filter '*.json' -File | Sort-Object LastWriteTime -Descending | Select-Object -First $cfg.keep_done)) {
    try {
        $d = Get-Content -LiteralPath $f.FullName -Raw | ConvertFrom-Json
        [void]$recent.Add([ordered]@{ id = $f.BaseName; name = (Get-Prop $d 'name' ''); project = (Get-Prop $d 'project' ''); thread = (Get-Prop $d 'thread' ''); result = (Get-Prop $d 'result' '');
            started = (Get-Prop $d 'started' ''); ended = (Get-Prop $d 'ended' ''); minutes = (Get-Prop $d 'minutes' '') })
    } catch { }
}
if (-not $Once -and $cfg.announce -and $env:LOCALAPPDATA) {
    try {
        $known = Join-Path $env:LOCALAPPDATA 'Lightsmith'
        New-Item -ItemType Directory -Force -Path $known | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $known 'job-queue.txt'), $QueueDir, (New-Object System.Text.UTF8Encoding($false)))
    } catch { Log "could not write job-queue.txt: $($_.Exception.Message)" }
}
Log "runner started (pid $PID, queue $QueueDir)"

try {
    if ($Once) {
        try { Pass } catch { Log "pass error: $($_.Exception.Message)" }
        while ($running.Count -gt 0) { Start-Sleep -Seconds 1; Check-Running }
        Write-Status
    } else {
        while ($true) {
            try { Ensure-Panel } catch { Log "panel start error: $($_.Exception.Message)" }
            try { Pass } catch { Log "pass error: $($_.Exception.Message)" }
            # Between passes a running job that has to make way is looked after every second.
            for ($i = 0; $i -lt $PollSeconds; $i++) {
                Start-Sleep -Seconds 1
                try {
                    Check-Away
                    if (-not $script:game -and @($running.Values | Where-Object { $_.job.gpu -or $_.job.away }).Count) { Check-Game }
                } catch { Log "watch error: $($_.Exception.Message)" }
            }
        }
    }
} finally {
    foreach ($id in @($running.Keys)) { Finish-Job $id 'stopped: the runner stopped' }
    Write-Status
    Log 'runner stopped'
    $mutex.ReleaseMutex()
}
