/// security-pc.js PS: each check as a fixed PowerShell script with no words from the chat in it (generated from Bob's
/// source as it is; paths go in as environment values).
pub const PS: &[(&str, &str)] = &[
    ("overview", r###"$ErrorActionPreference='SilentlyContinue'; $ProgressPreference='SilentlyContinue'
function D($d){ if($d){ try { ([datetime]$d).ToString('s') } catch { '' } } else { '' } }
$o=@{}
$s=Get-MpComputerStatus
if($s){ $o.defender=@{on=[bool]$s.AntivirusEnabled; realtime=[bool]$s.RealTimeProtectionEnabled; service=[bool]$s.AMServiceEnabled; tamper=[bool]$s.IsTamperProtected; behavior=[bool]$s.BehaviorMonitorEnabled; sigAgeDays=[int]$s.AntivirusSignatureAge; sigUpdated=(D $s.AntivirusSignatureLastUpdated); quickScan=(D $s.QuickScanEndTime); fullScan=(D $s.FullScanEndTime); mode="$($s.AMRunningMode)"} }
$o.av=@(Get-CimInstance -Namespace root/SecurityCenter2 -ClassName AntivirusProduct | ForEach-Object { @{name="$($_.displayName)"; state=[int]$_.productState} })
$o.firewall=@(Get-NetFirewallProfile | ForEach-Object { @{name="$($_.Name)"; on=("$($_.Enabled)" -eq 'True')} })
try { $au=(New-Object -ComObject Microsoft.Update.AutoUpdate).Results; $o.lastUpdate=(D $au.LastInstallationSuccessDate) } catch {}
$h=Get-HotFix | Where-Object { $_.InstalledOn } | Sort-Object InstalledOn -Descending | Select-Object -First 1
if($h){ $o.lastHotfix=(D $h.InstalledOn) }
$o.uac=(Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System').EnableLUA
$o | ConvertTo-Json -Depth 5 -Compress"###),
    ("threats", r###"$ErrorActionPreference='SilentlyContinue'; $ProgressPreference='SilentlyContinue'
function D($d){ if($d){ try { ([datetime]$d).ToString('s') } catch { '' } } else { '' } }
$t=@{}
Get-MpThreat | ForEach-Object { $t[[string]$_.ThreatID]=@{name="$($_.ThreatName)"; severity=[int]$_.SeverityID; active=[bool]$_.IsActive} }
$d=@(Get-MpThreatDetection | Sort-Object InitialDetectionTime -Descending | Select-Object -First 25 | ForEach-Object { $x=$t[[string]$_.ThreatID]; @{id=[string]$_.ThreatID; name="$($x.name)"; severity=[int]$x.severity; active=[bool]$x.active; when=(D $_.InitialDetectionTime); status=[int]$_.ThreatStatusID; ok=[bool]$_.ActionSuccess; files=@($_.Resources | Select-Object -First 3 | ForEach-Object { "$_" })} })
@{detections=$d; err="$($Error[0])"} | ConvertTo-Json -Depth 5 -Compress"###),
    ("startup", r###"$ErrorActionPreference='SilentlyContinue'; $ProgressPreference='SilentlyContinue'
function D($d){ if($d){ try { ([datetime]$d).ToString('s') } catch { '' } } else { '' } }
$items=New-Object System.Collections.ArrayList
$keys='HKCU:\Software\Microsoft\Windows\CurrentVersion\Run','HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce','HKLM:\Software\Microsoft\Windows\CurrentVersion\Run','HKLM:\Software\Microsoft\Windows\CurrentVersion\RunOnce','HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run'
foreach($k in $keys){ $p=Get-ItemProperty $k; if($p){ $p.PSObject.Properties | Where-Object { $_.Name -notlike 'PS*' } | ForEach-Object { [void]$items.Add(@{where=($k -replace 'HKCU:','Your account' -replace 'HKLM:','Everyone'); name="$($_.Name)"; command="$($_.Value)"}) } } }
$sh=New-Object -ComObject WScript.Shell
foreach($f in @([Environment]::GetFolderPath('Startup'),[Environment]::GetFolderPath('CommonStartup'))){ if($f){ Get-ChildItem -LiteralPath $f -File | Where-Object { $_.Name -ne 'desktop.ini' } | ForEach-Object { $c=$_.FullName; if($_.Extension -eq '.lnk'){ try { $l=$sh.CreateShortcut($_.FullName); $c="`"$($l.TargetPath)`" $($l.Arguments)" } catch {} }; [void]$items.Add(@{where='Startup folder'; name=$_.Name; command=$c}) } } }
Get-ScheduledTask | Where-Object { $_.State -ne 'Disabled' -and $_.TaskPath -notlike '\Microsoft\*' } | Select-Object -First 60 | ForEach-Object { $a=$_.Actions | Select-Object -First 1; [void]$items.Add(@{where="Task Scheduler $($_.TaskPath)"; name="$($_.TaskName)"; command=("$($a.Execute) $($a.Arguments)").Trim(); com="$($a.ClassId)"}) }
$off=@{}
foreach($k in 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run','HKLM:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run','HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder','HKLM:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder'){ $p=Get-ItemProperty $k; if($p){ $p.PSObject.Properties | Where-Object { $_.Name -notlike 'PS*' } | ForEach-Object { if($_.Value -and ($_.Value[0] % 2) -eq 1){ $off[$_.Name]=1 } } } }
foreach($i in $items){
  $i.off=[bool]$off[$i.name]; $e=''
  if($i.command -match '^\s*"([^"]+)"'){ $e=$matches[1] } else {
    $acc=''; foreach($t in ("$($i.command)".Trim() -split ' ')){ if($acc){ $acc+=' ' }; $acc+=$t; $x=[Environment]::ExpandEnvironmentVariables($acc); if($x -match '\.(exe|com|bat|cmd|ps1|vbs|js|lnk)$' -and (Test-Path -LiteralPath $x)){ $e=$acc; break } }
    if(-not $e){ if($i.command -match '^\s*([^\s]+?\.(exe|com|bat|cmd|ps1|vbs|js|lnk))'){ $e=$matches[1] } elseif($i.command -match '^\s*([^\s]+)'){ $e=$matches[1] } }
  }
  $e=[Environment]::ExpandEnvironmentVariables($e)
  if($e -and -not (Split-Path $e -IsAbsolute)){ $w=Get-Command $e -ErrorAction SilentlyContinue | Select-Object -First 1; if($w){ $e=$w.Source } }
  $i.exe=$e; $i.exists=[bool]($e -and (Test-Path -LiteralPath $e))
  if($i.exists){ $g=Get-AuthenticodeSignature -LiteralPath $e; $i.sig="$($g.Status)"; if($g.SignerCertificate){ $i.signer=($g.SignerCertificate.Subject -replace '^CN=("?)([^",]+).*','$2') } }
}
@{items=@($items)} | ConvertTo-Json -Depth 5 -Compress"###),
    ("network", r###"$ErrorActionPreference='SilentlyContinue'; $ProgressPreference='SilentlyContinue'
function D($d){ if($d){ try { ([datetime]$d).ToString('s') } catch { '' } } else { '' } }
$p=@{}; Get-Process | ForEach-Object { $p[[int]$_.Id]=$_.ProcessName }
@{listen=@(Get-NetTCPConnection -State Listen | ForEach-Object { @{addr="$($_.LocalAddress)"; port=[int]$_.LocalPort; pid=[int]$_.OwningProcess; proc="$($p[[int]$_.OwningProcess])"} })} | ConvertTo-Json -Depth 4 -Compress"###),
    ("signature", r###"$ErrorActionPreference='SilentlyContinue'; $ProgressPreference='SilentlyContinue'
function D($d){ if($d){ try { ([datetime]$d).ToString('s') } catch { '' } } else { '' } }
$g=Get-AuthenticodeSignature -LiteralPath $env:BOB_SRC
@{sig="$($g.Status)"; signer=$(if($g.SignerCertificate){ $g.SignerCertificate.Subject -replace '^CN=("?)([^",]+).*','$2' } else { '' })} | ConvertTo-Json -Compress"###),
];
