# Tests the runner on a throwaway queue folder with a fake GPU lock. Touches nothing outside that folder (it never
# reads or writes the real lock file or the real queue) and removes the folder and every process it started.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File test.ps1

$ErrorActionPreference = 'Stop'
$runner = Join-Path $PSScriptRoot 'runner.ps1'
$q = Join-Path $env:TEMP ('npc-queue-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Path $q | Out-Null
$work = Join-Path $q 'work'; New-Item -ItemType Directory -Path $work | Out-Null
$lock = Join-Path $q 'fake-lock.txt'
@{ lock_path = $lock; reserve_ram_gb = 0; reserve_disk_gb = 1; refuse_paths = @('FORBIDDEN-PLACE'); keep_done = 50 } |
    ConvertTo-Json | Set-Content -LiteralPath (Join-Path $q 'queue-config.json')
New-Item -ItemType Directory -Path (Join-Path $q 'jobs') | Out-Null
New-Item -ItemType Directory -Path (Join-Path $q 'cancel') | Out-Null

$script:fails = 0
function Check([string]$what, $ok) {
    if ($null -ne $ok -and @($ok).Count -gt 0 -and [bool]$ok) { Write-Output "PASS  $what" } else { Write-Output "FAIL  $what"; $script:fails++ }
}
$go = @{ by = 'test'; at = (Get-Date).AddMinutes(-1).ToString('o') }
$n = 0
function Queue([hashtable]$job, [int]$ageMinutes = 10) {
    $script:n++
    $id = 'job{0:D2}-{1}' -f $script:n, $job.name
    if (-not $job.ContainsKey('workdir')) { $job.workdir = $work }
    $f = Join-Path $q "jobs\$id.json"
    ($job | ConvertTo-Json -Depth 4) | Set-Content -LiteralPath $f
    (Get-Item -LiteralPath $f).LastWriteTime = (Get-Date).AddMinutes(-$ageMinutes)   # queued time, oldest first
    return $id
}
function RunOnce { & powershell -NoProfile -ExecutionPolicy Bypass -File $runner -QueueDir $q -Once; if ($LASTEXITCODE) { throw "runner exited $LASTEXITCODE" } }
function Result([string]$folder, [string]$id) {
    $p = Join-Path $q "$folder\$id.json"
    if (Test-Path -LiteralPath $p) { return Get-Content -LiteralPath $p -Raw | ConvertFrom-Json }
    return $null
}
function Alive([string]$pidFile) {
    if (-not (Test-Path -LiteralPath $pidFile)) { return $false }
    $p = [int]((Get-Content -LiteralPath $pidFile -Raw).Trim())
    return [bool](Get-Process -Id $p -ErrorAction SilentlyContinue)
}
$sleeper = { param($name) "powershell -NoProfile -Command `"`$PID | Out-File -Encoding ascii $name; Start-Sleep 120`"" }

try {
    # Pass 1: plain jobs, refusals, a failure, a time limit, a left-behind child, RAM too big, GPU behind a foreign lock.
    'someone else, step: bench, started now' | Set-Content -LiteralPath $lock
    $ok      = Queue @{ name = 'ok'; command = 'echo hello-from-job'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go }
    $noGo    = Queue @{ name = 'nogo'; command = 'echo x'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1 }
    $refused = Queue @{ name = 'refused'; command = 'dir C:\FORBIDDEN-PLACE'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go }
    $future  = Queue @{ name = 'future'; command = 'echo x'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = @{ by = 'test'; at = (Get-Date).AddDays(1).ToString('o') } }
    $bad     = Queue @{ name = 'bad'; command = 'exit /b 3'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go }
    $slow    = Queue @{ name = 'slow'; command = (& $sleeper 'slow.pid'); ram_gb = 0.1; disk_gb = 0; max_minutes = 0.1; go = $go }
    $orphan  = Queue @{ name = 'orphan'; command = ('start "" /b ' + (& $sleeper 'orphan.pid') + ' & ping -n 3 127.0.0.1 >nul'); ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go }
    $silent  = Queue @{ name = 'silent'; command = 'ping -n 60 127.0.0.1 >nul'; ram_gb = 0.1; disk_gb = 0; max_minutes = 2; heartbeat_minutes = 0.05; go = $go }
    $beats   = Queue @{ name = 'beats'; command = 'for /l %%i in (1,1,4) do (echo beat>"%NPC_QUEUE_HEARTBEAT%" & ping -n 2 127.0.0.1 >nul)'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; heartbeat_minutes = 0.05; go = $go }
    $huge    = Queue @{ name = 'huge'; command = 'echo x'; ram_gb = 100000; disk_gb = 0; max_minutes = 1; go = $go }
    $gpuB    = Queue @{ name = 'gpu-older'; command = ('type "' + $lock + '" > seen.txt'); gpu = $true; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go } 20
    $gpuA    = Queue @{ name = 'gpu-newer'; command = 'echo second-gpu'; gpu = $true; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go } 5
    RunOnce

    $r = Result 'done' $ok
    Check 'a plain job runs and is marked done' ($null -ne $r -and $r.result -eq 'ok')
    Check 'its output is in its log' ((Get-Content -LiteralPath (Join-Path $q "logs\$ok.log") -Raw -ErrorAction SilentlyContinue) -match 'hello-from-job')
    Check 'a job with no go stamp is refused' ((Result 'rejected' $noGo).refused -match 'go stamp')
    Check 'a job touching a refused path is refused' ((Result 'rejected' $refused).refused -match 'refused path')
    Check 'a go stamp in the future is refused' ((Result 'rejected' $future).refused -match 'future')
    Check 'a failing job is marked failed with its exit code' ((Result 'failed' $bad).exit_code -eq 3)
    Check 'a job past its longest run time is stopped' ((Result 'failed' $slow).result -match 'longest run time')
    Check 'the stopped job leaves no process' (-not (Alive (Join-Path $work 'slow.pid')))
    Check 'a finished job leaves no background process behind' ((Result 'done' $orphan) -and (Test-Path (Join-Path $work 'orphan.pid')) -and -not (Alive (Join-Path $work 'orphan.pid')))
    Check 'a job whose heartbeat stops is stopped' ((Result 'failed' $silent).result -match 'heartbeat')
    Check 'a job that keeps its heartbeat runs to the end' ((Result 'done' $beats).result -eq 'ok')
    $st = Get-Content -LiteralPath (Join-Path $q 'status.json') -Raw | ConvertFrom-Json
    Check 'a job needing too much RAM waits, with the reason' ((Test-Path (Join-Path $q "jobs\$huge.json")) -and (@($st.next | Where-Object { $_.id -eq $huge -and $_.why -match 'RAM' }).Count -eq 1))
    Check 'a GPU job waits while the old lock file exists' ((Test-Path (Join-Path $q "jobs\$gpuB.json")) -and (@($st.next | Where-Object { $_.id -eq $gpuB -and $_.why -match 'someone else' }).Count -eq 1))
    Check 'the foreign lock is left alone' ((Get-Content -LiteralPath $lock -Raw) -match 'someone else')
    Check 'status.txt is written' ((Get-Content -LiteralPath (Join-Path $q 'status.txt') -Raw) -match 'Running \(0\)')

    # Pass 2: lock gone. The older GPU job runs first and holds the lock; the newer one waits for the GPU.
    Remove-Item -LiteralPath $lock
    RunOnce
    Check 'the oldest GPU job runs first' ((Result 'done' $gpuB) -and (Test-Path (Join-Path $q "jobs\$gpuA.json")))
    Check 'the runner holds the lock while its GPU job runs' ((Get-Content -LiteralPath (Join-Path $work 'seen.txt') -Raw -ErrorAction SilentlyContinue) -match 'queue-runner')
    Check 'the runner frees the lock afterwards' (-not (Test-Path -LiteralPath $lock))

    # Pass 3: cancel a waiting job, then the newer GPU job runs.
    New-Item -ItemType File -Path (Join-Path $q "cancel\$huge") | Out-Null
    RunOnce
    Check 'a waiting job can be cancelled' ((Test-Path (Join-Path $q "rejected\$huge.json")) -and -not (Test-Path (Join-Path $q "jobs\$huge.json")))
    Check 'the next GPU job runs once the GPU is free' ($null -ne (Result 'done' $gpuA))

    # Pass 4: a bumped job goes before an older one.
    $older = Queue @{ name = 'gpu-old'; command = 'echo x'; gpu = $true; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go } 30
    $bumpd = Queue @{ name = 'gpu-bumped'; command = 'echo y'; gpu = $true; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go } 1
    New-Item -ItemType File -Path (Join-Path $q "bump\$bumpd") -Force | Out-Null
    RunOnce
    Check 'a bumped job runs before an older one' ((Result 'done' $bumpd) -and (Test-Path (Join-Path $q "jobs\$older.json")))
    RunOnce
    Check 'nothing is left running' (@(Get-ChildItem -LiteralPath (Join-Path $q 'running') -Filter '*.json').Count -eq 0)
}
catch { Write-Output "ERROR $($_.Exception.Message) at line $($_.InvocationInfo.ScriptLineNumber)"; $script:fails++ }
finally {
    if ($script:fails) {
        # Show what the runner saw before the folder goes.
        Write-Output '--- status.txt'; Get-Content -LiteralPath (Join-Path $q 'status.txt') -ErrorAction SilentlyContinue
        Write-Output '--- runner.log'; Get-Content -LiteralPath (Join-Path $q 'logs\runner.log') -ErrorAction SilentlyContinue
        foreach ($f in @(Get-ChildItem -LiteralPath (Join-Path $q 'logs') -Filter '*gpu*' -ErrorAction SilentlyContinue)) { Write-Output "--- $($f.Name)"; Get-Content -LiteralPath $f.FullName }
        foreach ($d in 'jobs', 'running', 'done', 'failed', 'rejected') { Write-Output "--- $d"; Get-ChildItem -LiteralPath (Join-Path $q $d) -Name -ErrorAction SilentlyContinue }
        foreach ($f in @(Get-ChildItem -LiteralPath (Join-Path $q 'failed') -Filter '*gpu*' -ErrorAction SilentlyContinue)) { Write-Output "--- failed\$($f.Name)"; Get-Content -LiteralPath $f.FullName }
        Write-Output '--- work'; Get-ChildItem -LiteralPath $work -Name -ErrorAction SilentlyContinue
    }
    foreach ($p in @(Get-ChildItem -LiteralPath $work -Filter '*.pid' -ErrorAction SilentlyContinue)) {
        $id = [int]((Get-Content -LiteralPath $p.FullName -Raw).Trim())
        Stop-Process -Id $id -Force -ErrorAction SilentlyContinue
    }
    Remove-Item -LiteralPath $q -Recurse -Force -ErrorAction SilentlyContinue
}
if ($script:fails) { Write-Output "$script:fails failed"; exit 1 }
Write-Output 'all passed'
