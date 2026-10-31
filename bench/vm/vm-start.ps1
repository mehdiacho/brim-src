# The VM half of vm-run.ps1, run over SSH. SSH sessions have no desktop, so this unpacks the files,
# starts vm-go.ps1 on the signed-in desktop through a scheduled task, waits, prints the test's
# output, and zips up everything the test wrote into C:\brim-tests\result.zip.
param([Parameter(Mandatory)][string]$Script, [string]$WithB64 = '', [int]$TimeoutMinutes = 30)
$ErrorActionPreference = 'Stop'
$box = 'C:\brim-tests'
$x = 'C:\vmx'
Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
Remove-Item $x, "$box\done.txt", "$box\out.log", "$box\result.zip" -Recurse -Force -ErrorAction SilentlyContinue
Expand-Archive "$box\in.zip" $x -Force
$since = Get-Date

$action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File $box\vm-go.ps1 -Script $Script$(if ($WithB64) { " -WithB64 $WithB64" })"
$who = New-ScheduledTaskPrincipal -UserId 'brim' -LogonType Interactive -RunLevel Highest
Register-ScheduledTask -TaskName 'BrimLiveTest' -Action $action -Principal $who -Force | Out-Null
Start-ScheduledTask -TaskName 'BrimLiveTest'

$deadline = $since.AddMinutes($TimeoutMinutes)
while (-not (Test-Path "$box\done.txt") -and (Get-Date) -lt $deadline) { Start-Sleep 2 }
$finished = Test-Path "$box\done.txt"
if (-not $finished) { Stop-ScheduledTask -TaskName 'BrimLiveTest'; Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force }
if (Test-Path "$box\out.log") { Get-Content "$box\out.log" }

# Everything the test created or changed, except the exe we sent.
$pack = "$box\result"
Remove-Item $pack -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $pack | Out-Null
Get-ChildItem $x -Recurse -File | Where-Object { $_.LastWriteTime -gt $since -and $_.Name -ne 'brim.exe' } | ForEach-Object {
  $rel = $_.FullName.Substring($x.Length + 1)
  New-Item -ItemType Directory (Split-Path "$pack\$rel") -Force | Out-Null
  Copy-Item $_.FullName "$pack\$rel"
}
if (Test-Path "$box\out.log") { Copy-Item "$box\out.log" $pack }
$brimLog = "$env:SystemDrive\Users\brim\AppData\Local\Brim"
if (Test-Path $brimLog) { Copy-Item $brimLog "$pack\LocalAppData-Brim" -Recurse }
Compress-Archive "$pack\*" "$box\result.zip" -Force

if (-not $finished) { "Timed out after $TimeoutMinutes min"; exit 2 }
exit [int](Get-Content "$box\done.txt")
