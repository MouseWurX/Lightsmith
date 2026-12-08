# Installs the Lightsmith job queue runner as a scheduled task for the signed-in user. No admin rights needed.
# Run from the queue folder (the folder holding runner.ps1). Safe to run again: it replaces the task.

param([string]$TaskName = 'Lightsmith job queue runner')
$ErrorActionPreference = 'Stop'
$dir = $PSScriptRoot

foreach ($d in 'jobs', 'running', 'done', 'failed', 'rejected', 'cancel', 'logs') { New-Item -ItemType Directory -Force -Path (Join-Path $dir $d) | Out-Null }
if (-not (Test-Path -LiteralPath (Join-Path $dir 'queue-config.json'))) {
    Copy-Item -LiteralPath (Join-Path $dir 'queue-config.example.json') -Destination (Join-Path $dir 'queue-config.json')
}

$action = New-ScheduledTaskAction -Execute "$env:SystemRoot\System32\wscript.exe" -Argument ('"' + (Join-Path $dir 'start-hidden.vbs') + '"') -WorkingDirectory $dir
# Every 5 minutes: starts the runner if it is not running (it runs until stopped; one instance at a time).
$trigger = New-ScheduledTaskTrigger -Once -At (Get-Date).AddSeconds(30) -RepetitionInterval (New-TimeSpan -Minutes 5)
$settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -ExecutionTimeLimit ([TimeSpan]::Zero) `
    -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable
$principal = New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName $TaskName -Action $action -Trigger $trigger -Settings $settings -Principal $principal `
    -Description 'Starts queued jobs from this folder one at a time by need (GPU lock, RAM, disk). See README.md.' -Force | Out-Null
Start-ScheduledTask -TaskName $TaskName
Write-Output "Installed and started scheduled task '$TaskName' for $dir"
