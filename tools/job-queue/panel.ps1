# Job queue panel: a small web page on this PC (http://127.0.0.1:8791 by default) to watch and steer the queue.
#
# Pause and resume the queue, see each job's input (command, folder, needs, go) and its live output (the job's log),
# cancel a job, move a waiting job to the front. It only reads the queue's files and writes the same control files a
# person could (paused, cancel\<id>, bump\<id>); the runner stays the only thing that starts or stops jobs.
#
# Listens on 127.0.0.1 only, so nothing outside this PC can reach it. Windows PowerShell 5.1, no admin.
# runner.ps1 starts it when it is not running. Run by hand: powershell -File panel.ps1 [-Port 8791]

param(
    [string]$QueueDir = $PSScriptRoot,
    [int]$Port = 0
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2

if (-not $Port) {
    $Port = 8791
    $cfgFile = Join-Path $QueueDir 'queue-config.json'
    if (Test-Path -LiteralPath $cfgFile) {
        $c = Get-Content -LiteralPath $cfgFile -Raw | ConvertFrom-Json
        if ($c.PSObject.Properties['panel_port'] -and $c.panel_port) { $Port = [int]$c.panel_port }
    }
}

$ownerName = 'the owner'
$cfgFile1 = Join-Path $QueueDir 'queue-config.json'
if (Test-Path -LiteralPath $cfgFile1) { $c1 = Get-Content -LiteralPath $cfgFile1 -Raw | ConvertFrom-Json; if ($c1.PSObject.Properties['owner_name'] -and $c1.owner_name) { $ownerName = [string]$c1.owner_name } }

# One panel per queue folder.
$qkey = [BitConverter]::ToString([System.Security.Cryptography.SHA1]::Create().ComputeHash([System.Text.Encoding]::UTF8.GetBytes((Resolve-Path -LiteralPath $QueueDir).Path.ToLowerInvariant()))).Replace('-', '').Substring(0, 12)
$mutex = New-Object System.Threading.Mutex($false, "Global\npc-job-queue-panel-$qkey")
try { if (-not $mutex.WaitOne(0)) { exit 0 } } catch [System.Threading.AbandonedMutexException] { }

$utf8 = New-Object System.Text.UTF8Encoding($false)

function Read-Text([string]$path) {
    # Shared read, so a job still writing its log is never blocked.
    $fs = [System.IO.File]::Open($path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete)
    try { $sr = New-Object System.IO.StreamReader($fs, $utf8, $true); return $sr.ReadToEnd() } finally { $fs.Close() }
}
function Tail-Text([string]$path, [int]$maxBytes) {
    $fs = [System.IO.File]::Open($path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete)
    try {
        $start = [math]::Max(0, $fs.Length - $maxBytes)
        [void]$fs.Seek($start, [System.IO.SeekOrigin]::Begin)
        $buf = New-Object byte[] ($fs.Length - $start)
        $n = $fs.Read($buf, 0, $buf.Length)
        $text = [System.Text.Encoding]::UTF8.GetString($buf, 0, $n)
        if ($start -gt 0) { $text = "[earlier output cut]`n" + $text.Substring([math]::Min($text.Length, $text.IndexOf("`n") + 1)) }
        return $text
    } finally { $fs.Close() }
}

function Valid-Id([string]$id) { return ($id -match '^[A-Za-z0-9._-]{1,120}$') }

function Find-JobFile([string]$id) {
    foreach ($d in 'running', 'jobs', 'done', 'failed', 'rejected') {
        $p = Join-Path $QueueDir "$d\$id.json"
        if (Test-Path -LiteralPath $p) { return @{ path = $p; where = $d } }
    }
    return $null
}

function Api-State {
    $status = $null
    $sp = Join-Path $QueueDir 'status.json'
    if (Test-Path -LiteralPath $sp) { try { $status = (Read-Text $sp) | ConvertFrom-Json } catch { } }
    $rejected = @(Get-ChildItem -LiteralPath (Join-Path $QueueDir 'rejected') -Filter '*.json' -File -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -First 20 | ForEach-Object {
            $r = $null; try { $r = (Read-Text $_.FullName) | ConvertFrom-Json } catch { }
            $why = ''; if ($r -and $r.PSObject.Properties['refused']) { $why = $r.refused }
            [ordered]@{ id = $_.BaseName; why = $why; at = $_.LastWriteTime.ToString('yyyy-MM-dd HH:mm') } })
    $runnerAlive = $false
    if ($status -and $status.PSObject.Properties['updated']) {
        $u = [DateTimeOffset]::MinValue
        if ([DateTimeOffset]::TryParse(($status.updated -replace ' ([+-]\d\d:\d\d)$', '$1'), [ref]$u)) { $runnerAlive = (([DateTimeOffset]::Now - $u).TotalSeconds -lt 60) }
    }
    $pauseInfo = $null
    $pp = Join-Path $QueueDir 'paused'
    if (Test-Path -LiteralPath $pp) { try { $pauseInfo = (Read-Text $pp) | ConvertFrom-Json } catch { $pauseInfo = [ordered]@{ by = 'unknown'; at = ''; from = '' } } }
    return [ordered]@{ paused = $pauseInfo; runner_alive = $runnerAlive; status = $status; rejected = $rejected }
}

function Api-Job([string]$id) {
    $f = Find-JobFile $id
    if (-not $f) { return $null }
    $log = Join-Path $QueueDir "logs\$id.log"
    $out = ''
    if (Test-Path -LiteralPath $log) { $out = Tail-Text $log 200000 }
    return [ordered]@{ id = $id; where = $f.where; job = ((Read-Text $f.path) | ConvertFrom-Json); output = $out }
}

# Everything using this PC, queued or not: the GPU lock, GPU users, the biggest RAM users.
$lockPath = Join-Path (Split-Path -Parent $QueueDir) 'bob-test-lock.txt'
$cfgFile2 = Join-Path $QueueDir 'queue-config.json'
$reserveRam = 3; $reserveDisk = 10   # the runner's floors (same defaults as runner.ps1), drawn on the bars
if (Test-Path -LiteralPath $cfgFile2) {
    $c2 = Get-Content -LiteralPath $cfgFile2 -Raw | ConvertFrom-Json
    if ($c2.PSObject.Properties['lock_path'] -and $c2.lock_path) { $lockPath = [string]$c2.lock_path }
    if ($c2.PSObject.Properties['reserve_ram_gb']) { $reserveRam = [double]$c2.reserve_ram_gb }
    if ($c2.PSObject.Properties['reserve_disk_gb']) { $reserveDisk = [double]$c2.reserve_disk_gb }
}
$smi = $null
foreach ($cand in @("$env:SystemRoot\System32\nvidia-smi.exe", "$env:ProgramFiles\NVIDIA Corporation\NVSMI\nvidia-smi.exe")) { if (Test-Path -LiteralPath $cand) { $smi = $cand; break } }

function Api-Machine {
    $lock = $null
    if (Test-Path -LiteralPath $lockPath) { try { $lock = (Read-Text $lockPath).Trim() } catch { $lock = 'unreadable' } }
    $gpu = $null; $gpuApps = @()
    if ($smi) {
        try {
            $g = (& $smi --query-gpu=name,utilization.gpu,memory.used,memory.total --format=csv,noheader,nounits 2>$null | Select-Object -First 1).Split(',') | ForEach-Object { $_.Trim() }
            $gpu = [ordered]@{ name = $g[0]; busy_pct = [int]$g[1]; vram_used_gb = [math]::Round([double]$g[2] / 1024, 1); vram_total_gb = [math]::Round([double]$g[3] / 1024, 1) }
            foreach ($line in @(& $smi --query-compute-apps=pid,used_memory --format=csv,noheader,nounits 2>$null)) {
                $a = $line.Split(',') | ForEach-Object { $_.Trim() }
                if ($a.Count -ge 2 -and $a[0] -match '^\d+$') { $gpuApps += , @{ pid = [int]$a[0]; vram_gb = [math]::Round([double]$a[1] / 1024, 1) } }
            }
        } catch { }
    }
    $procs = @{}
    foreach ($p in @(Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name, CommandLine, WorkingSetSize, CreationDate)) { $procs[[int]$p.ProcessId] = $p }
    $want = @{}
    foreach ($a in $gpuApps) { $want[$a.pid] = $a.vram_gb }
    foreach ($p in @($procs.Values | Sort-Object WorkingSetSize -Descending | Select-Object -First 12)) { if (-not $want.ContainsKey([int]$p.ProcessId)) { $want[[int]$p.ProcessId] = $null } }
    $list = @(foreach ($procId in $want.Keys) {
        $p = $procs[$procId]; if (-not $p) { continue }
        $cmd = [string]$p.CommandLine; if ($cmd.Length -gt 400) { $cmd = $cmd.Substring(0, 400) + ' ...' }
        $started = ''; if ($p.CreationDate) { $started = ([DateTime]$p.CreationDate).ToString('yyyy-MM-dd HH:mm') }
        [ordered]@{ pid = $procId; name = $p.Name; ram_gb = [math]::Round($p.WorkingSetSize / 1GB, 1); vram_gb = $want[$procId]; started = $started; command = $cmd }
    })
    $list = @($list | Sort-Object { if ($null -ne $_.vram_gb) { 0 } else { 1 } }, { - $_.ram_gb })
    Add-Type -AssemblyName Microsoft.VisualBasic
    $ci = New-Object Microsoft.VisualBasic.Devices.ComputerInfo
    # Fixed drives (DriveType 3), for the disk bars.
    $disks = @(foreach ($d in @(Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' -Property DeviceID, FreeSpace, Size, VolumeName)) {
        if (-not $d.Size) { continue }
        [ordered]@{ drive = $d.DeviceID; label = [string]$d.VolumeName; free_gb = [math]::Round($d.FreeSpace / 1GB, 1); total_gb = [math]::Round($d.Size / 1GB, 1) }
    })
    return [ordered]@{ lock = $lock; lock_path = $lockPath; gpu = $gpu; available_ram_gb = [math]::Round($ci.AvailablePhysicalMemory / 1GB, 1); total_ram_gb = [math]::Round($ci.TotalPhysicalMemory / 1GB, 1)
        reserve_ram_gb = $reserveRam; reserve_disk_gb = $reserveDisk; disks = $disks; processes = $list }
}

# Stops one process and everything it started. Refuses Windows' own and the queue's own processes.
function Stop-ProcessTree([int]$procId) {
    if ($procId -le 4 -or $procId -eq $PID) { return 'refused: system or panel process' }
    $p = Get-CimInstance Win32_Process -Filter "ProcessId=$procId"
    if (-not $p) { return 'no such process' }
    $protected = @('csrss.exe', 'wininit.exe', 'winlogon.exe', 'services.exe', 'lsass.exe', 'smss.exe', 'svchost.exe', 'dwm.exe', 'explorer.exe', 'System', 'Registry', 'MemCompression')
    if ($protected -contains $p.Name) { return "refused: $($p.Name) is part of Windows" }
    if ([string]$p.CommandLine -like '*runner.ps1*') { return 'refused: that is the queue runner (use Pause instead)' }
    & taskkill.exe /T /F /PID $procId 2>&1 | Out-Null
    return 'stopped'
}

function Send([System.IO.Stream]$s, [int]$code, [string]$type, [string]$body) {
    $reason = @{ 200 = 'OK'; 400 = 'Bad Request'; 403 = 'Forbidden'; 404 = 'Not Found'; 405 = 'Method Not Allowed'; 500 = 'Internal Server Error' }[$code]
    $bytes = $utf8.GetBytes($body)
    $head = "HTTP/1.1 $code $reason`r`nContent-Type: $type; charset=utf-8`r`nContent-Length: $($bytes.Length)`r`nCache-Control: no-store`r`nX-Content-Type-Options: nosniff`r`nConnection: close`r`n`r`n"
    $hb = [System.Text.Encoding]::ASCII.GetBytes($head)
    $s.Write($hb, 0, $hb.Length); $s.Write($bytes, 0, $bytes.Length); $s.Flush()
}
function Json($o) { return ($o | ConvertTo-Json -Depth 8 -Compress) }

# The page is read on every visit, so a new panel.html shows on the next reload with no restart.
$pagePath = Join-Path $PSScriptRoot 'panel.html'

function Handle([System.Net.Sockets.TcpClient]$client) {
    $client.ReceiveTimeout = 1000
    $s = $client.GetStream()
    $reader = New-Object System.IO.StreamReader($s, [System.Text.Encoding]::ASCII, $false, 4096, $true)
    $first = $reader.ReadLine()
    if (-not $first) { return }
    $headers = @{}
    while ($true) { $l = $reader.ReadLine(); if (-not $l) { break }; $i = $l.IndexOf(':'); if ($i -gt 0) { $headers[$l.Substring(0, $i).Trim().ToLowerInvariant()] = $l.Substring($i + 1).Trim() } }
    $parts = $first.Split(' ')
    if ($parts.Count -lt 2) { Send $s 400 'text/plain' 'bad request'; return }
    $method = $parts[0]; $target = $parts[1]
    $path = $target; $query = @{}
    $qi = $target.IndexOf('?')
    if ($qi -ge 0) {
        $path = $target.Substring(0, $qi)
        foreach ($kv in $target.Substring($qi + 1).Split('&')) { $e = $kv.Split('=', 2); if ($e.Count -eq 2) { $query[$e[0]] = [Uri]::UnescapeDataString($e[1]) } }
    }
    # Only pages on this PC: the Host must be ours (blocks DNS rebinding).
    $hostH = ''; if ($headers.ContainsKey('host')) { $hostH = $headers['host'] }
    if ($hostH -ne "127.0.0.1:$Port" -and $hostH -ne "localhost:$Port") { Send $s 403 'text/plain' 'forbidden'; return }

    if ($method -eq 'GET' -and $path -eq '/') { Send $s 200 'text/html' (Read-Text $pagePath); return }
    if ($method -eq 'GET' -and $path -eq '/api/state') { Send $s 200 'application/json' (Json (Api-State)); return }
    if ($method -eq 'GET' -and $path -eq '/api/machine') { Send $s 200 'application/json' (Json (Api-Machine)); return }
    if ($method -eq 'GET' -and $path -eq '/api/job') {
        $id = [string]$query['id']
        if (-not (Valid-Id $id)) { Send $s 400 'text/plain' 'bad id'; return }
        $j = Api-Job $id
        if (-not $j) { Send $s 404 'text/plain' 'no such job'; return }
        Send $s 200 'application/json' (Json $j); return
    }
    if ($method -eq 'POST') {
        # A custom header that other web pages cannot send without asking first, so only this page can press buttons.
        if (-not $headers.ContainsKey('x-npc-queue')) { Send $s 403 'text/plain' 'forbidden'; return }
        switch ($path) {
            '/api/pause' {
                # Pressed on this PC's own panel, so it is the owner (owner_name in queue-config.json).
                $o = [ordered]@{ by = $ownerName; at = [DateTimeOffset]::Now.ToString('yyyy-MM-dd HH:mm:ss zzz'); from = 'the queue panel on this PC' }
                [System.IO.File]::WriteAllText((Join-Path $QueueDir 'paused'), ($o | ConvertTo-Json -Compress), $utf8)
                Send $s 200 'application/json' '{"ok":true}'; return
            }
            '/api/resume' { Remove-Item -LiteralPath (Join-Path $QueueDir 'paused') -Force -ErrorAction SilentlyContinue; Send $s 200 'application/json' '{"ok":true}'; return }
            '/api/kill' {
                $procId = 0
                if (-not [int]::TryParse([string]$query['pid'], [ref]$procId)) { Send $s 400 'text/plain' 'bad pid'; return }
                Send $s 200 'application/json' (Json @{ result = (Stop-ProcessTree $procId) }); return
            }
            '/api/release-lock' {
                Remove-Item -LiteralPath $lockPath -Force -ErrorAction SilentlyContinue
                Send $s 200 'application/json' '{"ok":true}'; return
            }
            { $_ -eq '/api/cancel' -or $_ -eq '/api/bump' } {
                $id = [string]$query['id']
                if (-not (Valid-Id $id)) { Send $s 400 'text/plain' 'bad id'; return }
                $folder = 'cancel'; if ($path -eq '/api/bump') { $folder = 'bump' }
                New-Item -ItemType File -Force -Path (Join-Path $QueueDir "$folder\$id") | Out-Null
                Send $s 200 'application/json' '{"ok":true}'; return
            }
        }
        Send $s 404 'text/plain' 'not found'; return
    }
    Send $s 405 'text/plain' 'method not allowed'
}

$listener = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, $Port)
$listener.Start()
try {
    while ($true) {
        $client = $listener.AcceptTcpClient()
        try { Handle $client } catch { try { Send $client.GetStream() 500 'text/plain' 'error' } catch { } } finally { $client.Close() }
    }
} finally {
    $listener.Stop()
    $mutex.ReleaseMutex()
}
