# Smoke test: Brim shows a notification. Starts Brim with notifications in the notch, raises one
# under a test app ID, checks Brim's log says it showed it, and shoots the top of the screen as
# notch-toast.png. Restores settings.txt and removes everything the test made.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [string]$Shot = "$PSScriptRoot\notch-toast.png")
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class T {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
}
'@
[T]::SetProcessDPIAware() | Out-Null
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
# Brim skips apps whose name starts with "brim", so the test app's doesn't.
$test = 'Test.BrimToast'
$aumKey = "HKCU:\Software\Classes\AppUserModelId\$test"
$setKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\$test"
$data = "$env:LOCALAPPDATA\Brim"; $log = "$data\brim.log"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
# A killed Brim can take a while to go and let go of its single-instance lock.
function stop-brim { $p = Get-Process brim -ErrorAction SilentlyContinue; $p | Stop-Process -Force; $p | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue }
$fails = 0
Copy-Item $settings $backup -Force
try {
  New-Item $aumKey -Force | Out-Null
  Set-ItemProperty $aumKey DisplayName 'Brim toast test'
  stop-brim
  ((Get-Content $backup) | Where-Object { $_ -notlike 'toast_style=*' }) + 'toast_style=notch' | Set-Content $settings
  $from = @(Get-Content $log -ErrorAction SilentlyContinue).Count
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  for ($i = 0; $i -lt 100 -and [T]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  if ([T]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero) { throw 'Brim did not start' }
  Start-Sleep -Seconds 5

  $d = New-Object Windows.Data.Xml.Dom.XmlDocument
  $d.LoadXml('<toast><visual><binding template="ToastGeneric"><text>Brim test</text><text>Mirrored from Action Center</text></binding></visual></toast>')
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($test).Show((New-Object Windows.UI.Notifications.ToastNotification $d))
  Start-Sleep -Seconds 3

  $sw = [T]::GetSystemMetrics(0); $w = 1200; $h = 220
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen([int](($sw - $w) / 2), 0, 0, 0, $b.Size); $g.Dispose(); $b.Save($Shot); $b.Dispose()

  $lines = @(Get-Content $log | Select-Object -Skip $from | Select-String 'toast: ' | ForEach-Object { $_.Line })
  $lines | ForEach-Object { "  $_" }
  if ($lines -match 'toast: showing one, 0 waiting') { 'PASS  Brim showed the notification' } else { 'FAIL  Brim logged no "toast: showing one, 0 waiting"'; $fails++ }
} finally {
  stop-brim
  Copy-Item $backup $settings -Force; Remove-Item $backup
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
  Remove-Item $setKey -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item $aumKey -Recurse -Force -ErrorAction SilentlyContinue
}
if ($fails) { "FAILED: $fails" } else { 'ALL PASSED' }
