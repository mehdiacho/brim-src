# The notifications page end to end, with a test app ID only. Backs up settings.txt and opens Brim on
# the notifications page. Seven toasts arrive before Brim starts (the first poll should list them),
# one more while it runs. Then: open the panel by putting the cursor on the notch, scroll the list,
# hover a row, click one (the test app can't start, so that only logs), and remove another from the
# notification centre (it should leave the list). Messages go to Brim's window only; the cursor is
# put back where it was. Restores settings.txt and removes everything the test made.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe')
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
function brim { $h = [H]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function wrect { $r = New-Object H+RECT; [H]::GetWindowRect((brim), [ref]$r) | Out-Null; $r }
function shot($name) {
  $r = wrect; $w = $r.R - $r.L; $h = [int](200 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $PSScriptRoot "hist-$name.png")); $b.Dispose()
}
# Client point in DIPs -> lParam, and the matching screen point.
function lpar($x, $y) { [IntPtr](([int]($y * $scale) -shl 16) -bor ([int]($x * $scale) -band 0xFFFF)) }
function screen($x, $y) { $r = wrect; @(($r.L + [int]($x * $scale)), ($r.T + [int]($y * $scale))) }
function point($x, $y) {
  $p = screen $x $y; [H]::SetCursorPos($p[0], $p[1]) | Out-Null
  [H]::PostMessageW((brim), 0x0200, [IntPtr]0, (lpar $x $y)) | Out-Null   # WM_MOUSEMOVE
}
function click($x, $y) {
  point $x $y; Start-Sleep -Milliseconds 150
  [H]::PostMessageW((brim), 0x0201, [IntPtr]1, (lpar $x $y)) | Out-Null   # WM_LBUTTONDOWN
  Start-Sleep -Milliseconds 80
  [H]::PostMessageW((brim), 0x0202, [IntPtr]0, (lpar $x $y)) | Out-Null   # WM_LBUTTONUP
}
function wheel($x, $y, $notches) {
  $p = screen $x $y
  $wp = [IntPtr]([int]((120 * $notches) -band 0xFFFF) -shl 16)
  [H]::PostMessageW((brim), 0x020A, $wp, [IntPtr](($p[1] -shl 16) -bor ($p[0] -band 0xFFFF))) | Out-Null
}
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$test = 'Test.History'
$aumKey = "HKCU:\Software\Classes\AppUserModelId\$test"
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"
$backup = Join-Path $PSScriptRoot 'settings.txt.bak'
function toast($title, $body, $tag) {
  $d = New-Object Windows.Data.Xml.Dom.XmlDocument
  $d.LoadXml("<toast><visual><binding template=`"ToastGeneric`"><text>$title</text><text>$body</text></binding></visual></toast>")
  $t = New-Object Windows.UI.Notifications.ToastNotification $d; $t.Tag = $tag; $t.Group = 'test'
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($test).Show($t)
}
$cursor = New-Object H+POINT; [H]::GetCursorPos([ref]$cursor) | Out-Null
Copy-Item $settings $backup -Force
try {
  New-Item $aumKey -Force | Out-Null
  Set-ItemProperty $aumKey DisplayName 'History test'
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  ((Get-Content $settings) | Where-Object { $_ -notlike 'page=*' }) + 'page=5' | Set-Content $settings
  $msgs = @(
    @('Lunch?', 'Are you free at one'), @('Build finished', 'brim release, 0 warnings'), @('Remove me', 'This one leaves the centre'),
    @('Package delivered', "Left at the door`nSigned by reception"), @('Meeting moved', 'Standup is at 10:30 now'),
    @('Click me', 'Activating this one'), @('Seventh', 'The oldest that should still fit on a scroll')
  )
  for ($i = $msgs.Count - 1; $i -ge 0; $i--) { toast $msgs[$i][0] $msgs[$i][1] "h$i"; Start-Sleep -Milliseconds 400 }
  Start-Sleep -Seconds 1
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  Start-Sleep -Seconds 6
  toast 'While Brim runs' 'Shown as a toast, then listed' 'live'
  Start-Sleep -Seconds 9

  $r = wrect; "window: $($r.L),$($r.T) $($r.R - $r.L)x$($r.B - $r.T) px"
  $cx = ($r.R - $r.L) / $scale / 2
  point $cx 12; Start-Sleep -Milliseconds 400; point $cx 14; Start-Sleep -Seconds 1.5
  shot '1-open'
  point $cx 90; Start-Sleep -Milliseconds 300
  wheel $cx 90 -1; Start-Sleep -Milliseconds 600; shot '2-scrolled'
  wheel $cx 90 1; Start-Sleep -Milliseconds 600
  point ($cx - 40) (38 + 10.5); Start-Sleep -Milliseconds 400; shot '3-hover'
  # Newest first: While Brim runs, Lunch, Build, Remove me, Package, Meeting, Click me (index 6).
  wheel $cx 90 -2; Start-Sleep -Milliseconds 600
  $rowY = 38 + 21 * 4 + 10.5    # scrolled by two, index 6 is the fifth row
  point ($cx - 40) $rowY; Start-Sleep -Milliseconds 300; shot '4-before-click'
  click ($cx - 40) $rowY; Start-Sleep -Seconds 1.5
  point $cx 90; Start-Sleep -Milliseconds 300; shot '5-clicked'
  [Windows.UI.Notifications.ToastNotificationManager]::History.Remove('h2', 'test', $test)
  Start-Sleep -Seconds 4.5; point $cx 92; Start-Sleep -Milliseconds 300; shot '6-removed-elsewhere'
} finally {
  [H]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force
  Remove-Item $aumKey -Recurse -Force -ErrorAction SilentlyContinue
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
}
"--- brim.log"
Get-Content "$data\brim.log" -Tail 40 | Select-String 'notification'
