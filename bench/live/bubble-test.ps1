# How a new notification appears, one style per run. Backs up settings.txt, sets toast_style, starts
# Brim, shows a test toast and grabs the window in a burst while it splits off; optionally points at /
# clicks a spot (DIPs) on it; then removes the toast from the notification centre and grabs the burst
# as it goes back in. Bursts are stitched into one contact sheet per phase. Messages go to Brim's
# window only; the cursor is put back. Restores settings.txt and removes everything the test made.
param(
  [string]$Style = 'split',
  [string]$Scenario = 'reminder',   # reminder gets past Do Not Disturb; '' for a plain toast
  [int]$Count = 1,                  # toasts to send
  [string]$Hover = '',              # 'x,y' to point at once it's out
  [string]$Click = '',              # 'x,y' to click once it's out
  [int]$After = 0,                  # after the click: park the pointer, then a shot every 2 s for this many seconds
  [switch]$Keep,                    # leave the toast up (no removal burst)
  [string]$Exe = 'X:\Projects\brim\target\release\brim.exe'
)
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class H {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
}
'@
[H]::SetProcessDPIAware() | Out-Null
$scale = 1.5
$out = Join-Path $PSScriptRoot "bubble-$Style"
New-Item $out -ItemType Directory -Force | Out-Null
Get-ChildItem $out -Filter *.png | Remove-Item
function brim { $h = [H]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function wrect { $r = New-Object H+RECT; [H]::GetWindowRect((brim), [ref]$r) | Out-Null; $r }
function grab { $r = wrect; $w = $r.R - $r.L; $h = [int](180 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose(); $b }
function shot($name) { $b = grab; $b.Save((Join-Path $out "$name.png")); $b.Dispose() }
# A burst of $n grabs, stitched top to bottom at half size with each frame's time on it.
function burst($name, $n, $every) {
  $frames = @(); $sw = [Diagnostics.Stopwatch]::StartNew()
  for ($i = 0; $i -lt $n; $i++) { $frames += , @((grab), $sw.ElapsedMilliseconds); Start-Sleep -Milliseconds $every }
  $fw = [int]($frames[0][0].Width / 2); $fh = [int]($frames[0][0].Height / 2)
  $sheet = New-Object Drawing.Bitmap $fw, ($fh * $n); $g = [Drawing.Graphics]::FromImage($sheet)
  $font = New-Object Drawing.Font 'Segoe UI', 9
  for ($i = 0; $i -lt $n; $i++) {
    $g.FillRectangle([Drawing.Brushes]::DimGray, 0, $fh * $i, $fw, $fh)
    $g.DrawImage($frames[$i][0], 0, $fh * $i, $fw, $fh)
    $g.DrawString("$($frames[$i][1]) ms", $font, [Drawing.Brushes]::Yellow, 4, $fh * $i + 4)
    $frames[$i][0].Dispose()
  }
  $g.Dispose(); $sheet.Save((Join-Path $out "$name.png")); $sheet.Dispose()
}
function lpar($x, $y) { [IntPtr](([int]($y * $scale) -shl 16) -bor ([int]($x * $scale) -band 0xFFFF)) }
function point($x, $y) { $r = wrect; [H]::SetCursorPos($r.L + [int]($x * $scale), $r.T + [int]($y * $scale)) | Out-Null
  [H]::PostMessageW((brim), 0x0200, [IntPtr]0, (lpar $x $y)) | Out-Null }
function click($x, $y) { point $x $y; Start-Sleep -Milliseconds 150
  [H]::PostMessageW((brim), 0x0201, [IntPtr]1, (lpar $x $y)) | Out-Null; Start-Sleep -Milliseconds 80
  [H]::PostMessageW((brim), 0x0202, [IntPtr]0, (lpar $x $y)) | Out-Null }

[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$test = 'Test.Bubble'
$aumKey = "HKCU:\Software\Classes\AppUserModelId\$test"
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"
$backup = Join-Path $PSScriptRoot 'settings.txt.bak'
function toast($title, $body, $tag) {
  $scen = if ($Scenario) { " scenario=`"$Scenario`"" } else { '' }
  $acts = if ($Scenario) { '<actions><action content="Snooze" arguments="snooze"/><action content="Dismiss" arguments="dismiss"/></actions>' } else { '' }
  $d = New-Object Windows.Data.Xml.Dom.XmlDocument
  $d.LoadXml("<toast$scen><visual><binding template=`"ToastGeneric`"><text>$title</text><text>$body</text></binding></visual>$acts</toast>")
  $t = New-Object Windows.UI.Notifications.ToastNotification $d; $t.Tag = $tag; $t.Group = 'test'
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($test).Show($t)
}
$cursor = New-Object H+POINT; [H]::GetCursorPos([ref]$cursor) | Out-Null
Copy-Item $settings $backup -Force
try {
  New-Item $aumKey -Force | Out-Null
  Set-ItemProperty $aumKey DisplayName 'Bubble test'
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  ((Get-Content $settings) | Where-Object { $_ -notlike 'toast_style=*' }) + "toast_style=$Style" | Set-Content $settings
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  Start-Sleep -Seconds 5
  # Park the pointer well away from the notch so it doesn't open.
  [H]::SetCursorPos(200, 700) | Out-Null
  $r = wrect; "window: $($r.L),$($r.T) $($r.R - $r.L)x$($r.B - $r.T) px"
  shot '0-before'
  for ($i = 0; $i -lt $Count; $i++) { toast "Stand-up in 5 minutes $i" 'Room 2, bring the roadmap' "b$i"; Start-Sleep -Milliseconds 150 }
  # The listener polls; catch the split whenever it lands.
  burst '1-out' 70 25
  Start-Sleep -Milliseconds 500; shot '2-out'
  if ($Hover) { $p = [double[]]($Hover -split ','); point $p[0] $p[1]; Start-Sleep -Milliseconds 400; shot '3-hover' }
  if ($Click) { $p = [double[]]($Click -split ','); click $p[0] $p[1]; burst '4-clicked' 50 25; Start-Sleep -Milliseconds 800; shot '5-after-click' }
  for ($t = 2; $t -le $After; $t += 2) { [H]::SetCursorPos(200, 700) | Out-Null; Start-Sleep -Seconds 2; shot "8-after-$t" }
  if (-not $Keep) {
    [H]::SetCursorPos(200, 700) | Out-Null
    for ($i = 0; $i -lt $Count; $i++) { [Windows.UI.Notifications.ToastNotificationManager]::History.Remove("b$i", 'test', $test) }
    burst '6-in' 70 25
    shot '7-gone'
  }
} finally {
  [H]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force
  Remove-Item $aumKey -Recurse -Force -ErrorAction SilentlyContinue
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
}
"--- brim.log"
Get-Content "$data\brim.log" -Tail 30 | Select-String 'notification|toast|held'
