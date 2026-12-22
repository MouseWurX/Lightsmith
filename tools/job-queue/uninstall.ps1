# Removes the runner's scheduled task and stops the runner. Leaves the queue folder and its results in place.
param([string]$TaskName = 'Lightsmith job queue runner')
$ErrorActionPreference = 'Stop'
# Also the task's name before the 8 Dec 2026 rename, so an older install is removed too.
foreach ($t in @($TaskName, ('np' + 'c job queue runner'))) {
    if (Get-ScheduledTask -TaskName $t -ErrorAction SilentlyContinue) {
        Stop-ScheduledTask -TaskName $t -ErrorAction SilentlyContinue
        Unregister-ScheduledTask -TaskName $t -Confirm:$false
    }
}
# The runner's own processes (its jobs die with it through their job objects).
Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" | Where-Object { $_.CommandLine -like "*$PSScriptRoot\runner.ps1*" } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
Write-Output "Removed scheduled task '$TaskName'"
