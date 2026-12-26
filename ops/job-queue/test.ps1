# Tests the runner on a throwaway queue folder with a fake GPU lock. Touches nothing outside that folder (it never
# reads or writes the real lock file or the real queue) and removes the folder and every process it started.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File test.ps1

$ErrorActionPreference = 'Stop'
$runner = Join-Path $PSScriptRoot 'runner.ps1'
$q = Join-Path $env:TEMP ('job-queue-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Path $q | Out-Null
$work = Join-Path $q 'work'; New-Item -ItemType Directory -Path $work | Out-Null
$lock = Join-Path $q 'fake-lock.txt'
# The game watch looks for a fake game this test starts itself (a renamed copy of ping), never for a real game.
$fakeGame = 'fake-game-' + [guid]::NewGuid().ToString('N').Substring(0, 6)
$testCfg = @{ owner_name = 'tester'; lock_path = $lock; reserve_ram_gb = 0; reserve_disk_gb = 1; refuse_paths = @('FORBIDDEN-PLACE'); keep_done = 50
    game_processes = @($fakeGame); game_close_seconds = 2; game_stop_ram_gb = 0.05; game_hook = 'echo hook-called'; announce = $false; away_quiet_minutes = 1; panel_port = (Get-Random -Minimum 40001 -Maximum 50000) }
$testCfg |
    ConvertTo-Json | Set-Content -LiteralPath (Join-Path $q 'queue-config.json')
New-Item -ItemType Directory -Path (Join-Path $q 'jobs') | Out-Null
New-Item -ItemType Directory -Path (Join-Path $q 'cancel') | Out-Null

$script:fails = 0
$panelProc = $null
function Check([string]$what, $ok) {
    if ($null -ne $ok -and @($ok).Count -gt 0 -and [bool]$ok) { Write-Output "PASS  $what" } else { Write-Output "FAIL  $what"; $script:fails++ }
}
$go = @{ by = 'test'; at = (Get-Date).AddMinutes(-1).ToString('o') }
$n = 0
function Queue([hashtable]$job, [int]$ageMinutes = 10) {
    $script:n++
    $id = 'job{0:D2}-{1}' -f $script:n, $job.name
    if (-not $job.ContainsKey('workdir')) { $job.workdir = $work }
    if (-not $job.ContainsKey('project')) { $job.project = 'test project' }
    if (-not $job.ContainsKey('thread')) { $job.thread = 'test thread' }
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
    $noProj  = Queue @{ name = 'noproj'; project = ''; command = 'echo x'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go }
    $slashed = Queue @{ name = 'slashed'; project = ''; thread = 'Other Project / some thread'; command = 'echo x'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go }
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
    Check 'a job that names no project is refused' ((Result 'rejected' $noProj).refused -match 'project')
    Check 'a thread written as "Project / thread" gives the project' ((Result 'done' $slashed).result -eq 'ok')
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

    # Panel: pause records who, the runner then starts nothing, resume removes the flag.
    $port = Get-Random -Minimum 20000 -Maximum 40000
    # One quoted argument string: Start-Process does not quote array items, and the queue folder has a space in it.
    $panelArgs = '-NoProfile -ExecutionPolicy Bypass -File "' + (Join-Path $PSScriptRoot 'panel.ps1') + '" -QueueDir "' + $q + '" -Port ' + $port
    $panelProc = Start-Process -FilePath powershell.exe -ArgumentList $panelArgs -NoNewWindow -PassThru -RedirectStandardError (Join-Path $q 'panel-err.txt')
    $base = "http://127.0.0.1:$port"
    $up = $false
    for ($i = 0; $i -lt 40 -and -not $up; $i++) { try { Invoke-RestMethod "$base/api/state" -TimeoutSec 2 | Out-Null; $up = $true } catch { Start-Sleep -Milliseconds 250 } }
    Check 'the panel answers on 127.0.0.1' $up
    if (-not $up) { Write-Output '--- panel errors'; Get-Content -LiteralPath (Join-Path $q 'panel-err.txt') -ErrorAction SilentlyContinue; throw 'panel did not start' }
    $forbidden = $false
    try { Invoke-WebRequest "$base/api/pause" -Method Post -UseBasicParsing -TimeoutSec 3 | Out-Null } catch { $forbidden = $true }
    Check 'a button press without the panel header is refused' ($forbidden -and -not (Test-Path (Join-Path $q 'paused')))
    Invoke-RestMethod "$base/api/pause" -Method Post -Headers @{ 'X-Npc-Queue' = '1' } -TimeoutSec 3 | Out-Null
    $pf = Get-Content -LiteralPath (Join-Path $q 'paused') -Raw -ErrorAction SilentlyContinue
    Check 'pause records who paused and when' ($pf -match '"by":"tester"' -and $pf -match '"at"')
    $held = Queue @{ name = 'held'; command = 'echo held'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go }
    RunOnce
    $st = Get-Content -LiteralPath (Join-Path $q 'status.json') -Raw | ConvertFrom-Json
    Check 'a paused queue starts nothing and says who paused it' ((Test-Path (Join-Path $q "jobs\$held.json")) -and (@($st.next | Where-Object { $_.id -eq $held -and $_.why -match 'paused by tester' }).Count -eq 1))
    Invoke-RestMethod "$base/api/resume" -Method Post -Headers @{ 'X-Npc-Queue' = '1' } -TimeoutSec 3 | Out-Null
    Check 'resume removes the pause flag' (-not (Test-Path (Join-Path $q 'paused')))
    RunOnce
    $jd = Invoke-RestMethod "$base/api/job?id=$held" -TimeoutSec 3
    Check 'the panel shows a job with its project, thread and output' ($jd.where -eq 'done' -and $jd.job.project -eq 'test project' -and $jd.job.thread -eq 'test thread' -and $jd.output -match 'held')
    $mach = Invoke-RestMethod "$base/api/machine" -TimeoutSec 15
    Check 'the panel lists what is using the PC' (@($mach.processes).Count -gt 0 -and $mach.total_ram_gb -gt 0)
    Stop-Process -Id $panelProc.Id -Force -ErrorAction SilentlyContinue

    # A job left in running\ by a stopped runner goes back to the queue and runs.
    $orph = 'job99-left-running'
    (@{ name = 'left'; project = 'test project'; thread = 'test thread'; command = 'echo again'; workdir = $work; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go } | ConvertTo-Json) | Set-Content -LiteralPath (Join-Path $q "running\$orph.json")
    RunOnce
    Check 'a job cut off by a runner restart is re-queued and runs' ((Result 'done' $orph).restarts -eq 1)

    # Pass 4: a bumped job goes before an older one.
    $older = Queue @{ name = 'gpu-old'; command = 'echo x'; gpu = $true; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go } 30
    $bumpd = Queue @{ name = 'gpu-bumped'; command = 'echo y'; gpu = $true; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go } 1
    New-Item -ItemType File -Path (Join-Path $q "bump\$bumpd") -Force | Out-Null
    RunOnce
    Check 'a bumped job runs before an older one' ((Result 'done' $bumpd) -and (Test-Path (Join-Path $q "jobs\$older.json")))
    RunOnce
    Check 'nothing is left running' (@(Get-ChildItem -LiteralPath (Join-Path $q 'running') -Filter '*.json').Count -eq 0)

    # Gaming: a game opening pauses the queue, stops the running GPU job and puts it back at the front; closing it resumes.
    $gameJob = Queue @{ name = 'gpu-gaming'; command = (& $sleeper 'game.pid'); gpu = $true; ram_gb = 0.1; disk_gb = 0; max_minutes = 5; go = $go }
    $keepJob = Queue @{ name = 'keep-gaming'; command = (& $sleeper 'keep.pid'); gpu = $false; ram_gb = 0.1; game = 'keep'; disk_gb = 0; max_minutes = 0.25; go = $go }
    $runnerProc = Start-Process -FilePath powershell.exe -ArgumentList ('-NoProfile -ExecutionPolicy Bypass -File "' + $runner + '" -QueueDir "' + $q + '" -PollSeconds 1') -NoNewWindow -PassThru
    function WaitFor([scriptblock]$cond, [int]$seconds = 40) { for ($i = 0; $i -lt $seconds * 4; $i++) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 250 }; return $false }
    Check 'the GPU job starts' (WaitFor { (Test-Path (Join-Path $q "running\$gameJob.json")) -and (Test-Path (Join-Path $work 'game.pid')) })
    $gameExe = Join-Path $q "$fakeGame.exe"
    Copy-Item -LiteralPath "$env:SystemRoot\System32\PING.EXE" -Destination $gameExe
    $gameProc = Start-Process -FilePath $gameExe -ArgumentList '-n 600 127.0.0.1' -NoNewWindow -PassThru -RedirectStandardOutput (Join-Path $q 'game-out.txt')
    Check 'a game opening puts the running GPU job back in the queue' (WaitFor { Test-Path (Join-Path $q "jobs\$gameJob.json") })
    Check 'the stopped job leaves no process' (WaitFor { -not (Alive (Join-Path $work 'game.pid')) } 10)
    $gj = Get-Content -LiteralPath (Join-Path $q "jobs\$gameJob.json") -Raw | ConvertFrom-Json
    Check 'it is marked as stopped for gaming and bumped to the front' ($gj.game_stops -eq 1 -and (Test-Path (Join-Path $q "bump\$gameJob")))
    Check 'the status says the queue is paused for gaming' (WaitFor { $s2 = Get-Content -LiteralPath (Join-Path $q 'status.json') -Raw -ErrorAction SilentlyContinue | ConvertFrom-Json -ErrorAction SilentlyContinue; $s2 -and $s2.paused -and $s2.paused.by -match 'gaming' } 10)
    $quick = Queue @{ name = 'during-game'; command = 'echo during'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go } 0
    Start-Sleep -Seconds 4
    Check 'nothing new starts while the game runs' ((Test-Path (Join-Path $q "jobs\$quick.json")) -and -not (Test-Path (Join-Path $q "running\$gameJob.json")))
    Start-Sleep -Seconds 12
    Check 'a "keep" job runs through the game and its clock waits' ((Test-Path (Join-Path $q "running\$keepJob.json")) -and (Alive (Join-Path $work 'keep.pid')))
    Stop-Process -Id $gameProc.Id -Force
    Check 'the queue resumes after the game closes' (WaitFor { (Result 'done' $quick) -and (Test-Path (Join-Path $q "running\$gameJob.json")) })
    $hl = Get-Content -LiteralPath (Join-Path $q 'logs\game-hook.log') -Raw -ErrorAction SilentlyContinue
    Check 'the game hook runs with pause, then resume' ($hl -match 'hook-called pause' -and $hl -match 'hook-called resume')
    Stop-Process -Id $runnerProc.Id -Force -ErrorAction SilentlyContinue
    # Stopped by force, the runner leaves its job in running\; clear the deck for the next part.
    Start-Sleep -Seconds 1
    foreach ($d in 'jobs', 'running', 'bump') { Get-ChildItem -LiteralPath (Join-Path $q $d) -File | Remove-Item -Force }
    Remove-Item -LiteralPath $lock -Force -ErrorAction SilentlyContinue

    # away_only: runs only while nobody uses the PC (a file here says how long that has been), and makes way.
    $idle = Join-Path $q 'idle.txt'; Set-Content -LiteralPath $idle '5'
    $awayJob = Queue @{ name = 'away'; command = (& $sleeper 'away.pid'); gpu = $true; ram_gb = 0.1; disk_gb = 0; max_minutes = 5; away_only = $true; go = $go } 60
    $later = Queue @{ name = 'later'; command = 'echo x'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; not_before = (Get-Date).AddHours(1).ToString('o'); go = $go }
    $over = Queue @{ name = 'over'; command = 'echo x'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; until = (Get-Date).AddMinutes(-1).ToString('o'); go = $go }
    $badTime = Queue @{ name = 'badtime'; command = 'echo x'; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; not_before = 'soon'; go = $go }
    $runnerProc = Start-Process -FilePath powershell.exe -ArgumentList ('-NoProfile -ExecutionPolicy Bypass -File "' + $runner + '" -QueueDir "' + $q + '" -PollSeconds 10 -IdleFile "' + $idle + '"') -NoNewWindow -PassThru
    function Next([string]$id) { $s3 = Get-Content -LiteralPath (Join-Path $q 'status.json') -Raw -ErrorAction SilentlyContinue | ConvertFrom-Json -ErrorAction SilentlyContinue; return (@($s3.next | Where-Object { $_.id -eq $id }) | Select-Object -First 1).why }
    Check 'an away_only job waits while the PC is in use' (WaitFor { (Next $awayJob) -match 'nobody uses the PC' })
    Check 'a job waits for its scheduled start' ((Next $later) -match 'scheduled for')
    Check 'a job whose hours have passed is put away' ((Result 'done' $over).result -match 'hours are over')
    Check 'a start that is no time is refused' ((Result 'rejected' $badTime).refused -match 'not_before')
    # An outside game watch once put the lock of a job that had ended back in place, and the queue stood still (Dec 26, 2026).
    'queue-runner (job tap1, project x, thread y), step: running queued job gone' | Set-Content -LiteralPath $lock
    Check 'an old lock of the runner, put back after its job ended, is freed' (WaitFor { -not (Test-Path -LiteralPath $lock) } 25)
    Set-Content -LiteralPath $idle '100'
    Check 'it starts once the PC has been quiet long enough' (WaitFor { Test-Path (Join-Path $work 'away.pid') })
    Set-Content -LiteralPath $idle '0'
    $t0 = Get-Date
    Check 'using the PC stops it, though a pass is 10 s away' (WaitFor { -not (Alive (Join-Path $work 'away.pid')) } 5)
    Write-Output "      stopped after $([math]::Round(((Get-Date) - $t0).TotalSeconds, 1)) s"
    Check 'it is back in the queue, behind the others, and the lock is free' (WaitFor { $f = Join-Path $q "jobs\$awayJob.json"; (Test-Path $f) -and (Get-Content -LiteralPath $f -Raw | ConvertFrom-Json).away_stops -eq 1 -and -not (Test-Path (Join-Path $q "bump\$awayJob")) -and -not (Test-Path -LiteralPath $lock) } 10)
    Remove-Item -LiteralPath (Join-Path $work 'away.pid')
    Set-Content -LiteralPath $idle '100'
    Check 'it carries on after the quiet time' (WaitFor { Test-Path (Join-Path $work 'away.pid') })
    $first = Queue @{ name = 'first'; command = 'echo first'; gpu = $true; ram_gb = 0.1; disk_gb = 0; max_minutes = 1; go = $go } 1
    Check 'another GPU job goes first' (WaitFor { Result 'done' $first })
    Check 'and the away_only job comes back after it' (WaitFor { (Test-Path (Join-Path $q "running\$awayJob.json")) -and (Get-Content -LiteralPath (Join-Path $q "running\$awayJob.json") -Raw | ConvertFrom-Json).away_stops -eq 2 })
    $gameProc = Start-Process -FilePath $gameExe -ArgumentList '-n 600 127.0.0.1' -NoNewWindow -PassThru -RedirectStandardOutput (Join-Path $q 'game-out2.txt')
    Check 'a game stops it too' (WaitFor { (Test-Path (Join-Path $q "jobs\$awayJob.json")) -and (Get-Content -LiteralPath (Join-Path $q "jobs\$awayJob.json") -Raw | ConvertFrom-Json).game_stops -eq 1 } 6)
    Stop-Process -Id $gameProc.Id -Force
    Check 'it comes back when the game has closed' (WaitFor { Test-Path (Join-Path $q "running\$awayJob.json") })
    Stop-Process -Id $runnerProc.Id -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
    foreach ($d in 'jobs', 'running') { Get-ChildItem -LiteralPath (Join-Path $q $d) -File | Remove-Item -Force }
    Remove-Item -LiteralPath $lock -Force -ErrorAction SilentlyContinue
    $ends = Queue @{ name = 'ends'; command = (& $sleeper 'ends.pid'); ram_gb = 0.1; disk_gb = 0; max_minutes = 5; until = (Get-Date).AddSeconds(8).ToString('o'); go = $go }
    RunOnce
    Check 'a running job stops when its hours are over, and is not a failure' ((Result 'done' $ends).result -match 'hours are over' -and -not (Alive (Join-Path $work 'ends.pid')))
}
catch { Write-Output "ERROR $($_.Exception.Message) at line $($_.InvocationInfo.ScriptLineNumber)"; $script:fails++ }
finally {
    if ($panelProc) { Stop-Process -Id $panelProc.Id -Force -ErrorAction SilentlyContinue }
    # The background runner, the panel it started and the fake game: every process whose command line names the test folder.
    Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -and $_.CommandLine.Contains($q) -and $_.ProcessId -ne $PID } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Milliseconds 500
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
