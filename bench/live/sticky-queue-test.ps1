# #45: a sticky notification (a reminder here) lets the ones behind it through. With a test app ID
# only. For each style: a reminder, which must stay up on its own; then two plain notifications,
# which must each get a turn after the reminder's next 5 s; then the reminder back, staying. Shots
# every 2 s as sticky-<style>-NN.png, and the log's toast lines. Restores settings.txt and removes
# everything the test made.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [string[]]$Styles = @('notch', 'below'))
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class S {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
}
'@
[S]::SetProcessDPIAware() | Out-Null
$sw = [S]::GetSystemMetrics(0)
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$test = 'Test.BrimSticky'
$aumKey = "HKCU:\Software\Classes\AppUserModelId\$test"
$setKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\$test"
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"
$backup = Join-Path $PSScriptRoot 'settings.txt.bak'
$fails = 0
# The top middle of the screen, where the notch and its notifications are.
function shot($name) {
  $w = 1400; $h = 420; $x = [int](($sw - $w) / 2)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($x, 0, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $PSScriptRoot "$name.png")); $b.Dispose()
}
function toast($xml, $tag) {
  $d = New-Object Windows.Data.Xml.Dom.XmlDocument; $d.LoadXml($xml)
  $t = New-Object Windows.UI.Notifications.ToastNotification $d; $t.Tag = $tag; $t.Group = 'test'
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($test).Show($t)
}
function plain($text) { "<toast><visual><binding template=`"ToastGeneric`"><text>$text</text><text>Should get a turn</text></binding></visual></toast>" }
$reminder = "<toast scenario=`"reminder`"><visual><binding template=`"ToastGeneric`"><text>Reminder: stays up</text><text>Steps aside for the others</text></binding></visual><actions><action content=`"Dismiss`" arguments=`"dismiss`" activationType=`"system`"/></actions></toast>"
Copy-Item $settings $backup -Force
try {
  New-Item $aumKey -Force | Out-Null
  Set-ItemProperty $aumKey DisplayName 'Sticky test'
  foreach ($style in $Styles) {
    "=== style $style"
    # A killed Brim can take a while to let go of its single-instance mutex.
    $p = Get-Process brim -ErrorAction SilentlyContinue; $p | Stop-Process -Force; $p | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue
    try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
    ((Get-Content $backup) | Where-Object { $_ -notlike 'toast_style=*' }) + "toast_style=$style" | Set-Content $settings
    $from = @(Get-Content "$data\brim.log" -ErrorAction SilentlyContinue).Count
    $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
    for ($i = 0; $i -lt 100 -and [S]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
    if ([S]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero) { throw 'Brim did not start' }
    Start-Sleep -Seconds 5
    toast $reminder 'reminder'
    Start-Sleep -Seconds 8; shot "sticky-$style-00-reminder-alone"
    toast (plain 'Chat one') 'one'; Start-Sleep -Milliseconds 300; toast (plain 'Chat two') 'two'
    for ($i = 1; $i -le 13; $i++) { Start-Sleep -Seconds 2; shot ("sticky-$style-{0:d2}" -f $i) }
    $lines = @(Get-Content "$data\brim.log" | Select-Object -Skip $from | Select-String 'toast: ' | ForEach-Object { $_.Line -replace '^\S+ ', '' })
    $lines | ForEach-Object { "  $_" }
    $want = @('toast: showing one (sticky), 0 waiting', 'toast: sticky one steps aside for 2 waiting', 'toast: showing one, 2 waiting', 'toast: showing one, 1 waiting', 'toast: showing one (sticky), 0 waiting')
    $ok = ($lines.Count -eq $want.Count) -and -not (Compare-Object $lines $want -SyncWindow 0)
    if ($ok) { "PASS  $style" } else { "FAIL  ${style}: expected`n    $($want -join "`n    ")"; $fails++ }
  }
} finally {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
  Remove-Item $setKey -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item $aumKey -Recurse -Force -ErrorAction SilentlyContinue
}
if ($fails) { "FAILED: $fails" } else { 'ALL PASSED' }
