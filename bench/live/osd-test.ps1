# Smoke test: start the clone, re-apply the current brightness (fires the power-setting
# notification without changing anything), grab the top band of the screen, stop the clone.
param([string] $Shot = "$PSScriptRoot\notch-brightness.png")
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$env:NOTCH_LOG = '1'
$log = "$env:LOCALAPPDATA\Notch\notch.log"
Remove-Item $log -ErrorAction SilentlyContinue
$p = Start-Process X:\Projects\windows-notch\target\release\notch.exe -PassThru
Start-Sleep 4

$level = (Get-CimInstance -Namespace root/wmi -ClassName WmiMonitorBrightness).CurrentBrightness
Get-CimInstance -Namespace root/wmi -ClassName WmiMonitorBrightnessMethods |
    Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{ Timeout = 0; Brightness = [byte]$level } | Out-Null
"brightness re-applied at $level"
Start-Sleep -Milliseconds 700

Add-Type -AssemblyName System.Drawing
Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);'
$sw = [W.U]::GetSystemMetrics(0)
$w = 900; $h = 120
$bmp = New-Object System.Drawing.Bitmap $w, $h
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen(($sw - $w) / 2, 0, 0, 0, $bmp.Size)
$bmp.Save($Shot)
Start-Sleep 2
Stop-Process $p -Force
Get-Content $log
