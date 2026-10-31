# The page tabs along the open panel's bottom edge. Backs up settings.txt and opens Brim on the Media
# page with new notifications under a bell, so none can cover the panel; no click is sent unless the
# panel is showing. Then: shoot the panel on Media (its tab open with its name), hover the
# Notifications tab, click it (straight there, no stepping through; shot mid-slide too), click the
# Shelf tab, wheel one notch (paging still works) and click Media again. `-Baseline` only shoots each page in turn, for a build without tabs.
# `-Arrows` (#99), in the NAS VM only, because real key presses go to whatever app is in front: with
# the panel open, Right goes to the next page, Left comes back and Left again wraps to the last page;
# with the panel closed, Right leaves the page alone.
# Messages go to Brim's window only; the cursor is put back where it was, and settings.txt is restored.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [switch]$Baseline, [int[]]$Pages = 0..5, [switch]$Arrows)
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
if ($Arrows -and $env:USERNAME -ne 'brim') { throw '-Arrows presses real keys, which reach the app in front: run it in the NAS VM (bench\vm\vm-run.ps1), not on a desktop in use.' }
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
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
}
'@
[H]::SetProcessDPIAware() | Out-Null
$scale = 1.5
function brim { $h = [H]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw "no Brim window (exited: $($script:proc.HasExited), code $($script:proc.ExitCode))" }; $h }
function wrect { $r = New-Object H+RECT; [H]::GetWindowRect((brim), [ref]$r) | Out-Null; $r }
function shot($name) {
  $r = wrect; $w = [int](700 * $scale); $h = [int](180 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $PSScriptRoot "tabs-$name.png")); $b.Dispose()
}
function lpar($x, $y) { [IntPtr](([int]($y * $scale) -shl 16) -bor ([int]($x * $scale) -band 0xFFFF)) }
function screen($x, $y) { $r = wrect; @(($r.L + [int]($x * $scale)), ($r.T + [int]($y * $scale))) }
function point($x, $y) {
  $p = screen $x $y; [H]::SetCursorPos($p[0], $p[1]) | Out-Null
  [H]::PostMessageW((brim), 0x0200, [IntPtr]0, (lpar $x $y)) | Out-Null   # WM_MOUSEMOVE
  # A real move of no distance: posted messages aren't input, and Brim closes the panel after 10 s
  # without any.
  [H]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero)   # MOUSEEVENTF_MOVE
}
# The panel is up when the current page's tab glyph is lit white: a notification over it, or a
# closed panel, must never take a click.
function panel-up($cx) {
  $p = screen ($cx - 7) 146; $b = New-Object Drawing.Bitmap 21, 21; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen($p[0], $p[1], 0, 0, $b.Size); $g.Dispose()
  $lit = 0; for ($x = 0; $x -lt 21; $x++) { for ($y = 0; $y -lt 21; $y++) { $c = $b.GetPixel($x, $y); if ($c.R -gt 200 -and $c.G -gt 200 -and $c.B -gt 200) { $lit++ } } }
  $b.Dispose(); $lit -ge 6
}
# Down and up back to back: the button isn't really held, so a real move between them drops the press.
function press($x, $y) {
  point $x $y; Start-Sleep -Milliseconds 150
  if (-not (panel-up (tab-x $script:on))) { throw "panel not showing; no click at $x,$y" }
  [H]::PostMessageW((brim), 0x0201, [IntPtr]1, (lpar $x $y)) | Out-Null   # WM_LBUTTONDOWN
  [H]::PostMessageW((brim), 0x0202, [IntPtr]0, (lpar $x $y)) | Out-Null   # WM_LBUTTONUP
  Start-Sleep -Milliseconds 150
}
# Wheel notches over a window point (negative: down, the next page). Wheel messages carry screen
# coordinates.
function wheel($x, $y, $notches) {
  point $x $y; Start-Sleep -Milliseconds 100
  $p = screen $x $y; $l = [IntPtr](($p[1] -shl 16) -bor ($p[0] -band 0xFFFF))
  for ($i = 0; $i -lt [math]::Abs($notches); $i++) {
    $d = if ($notches -lt 0) { -120 } else { 120 }
    [H]::PostMessageW((brim), 0x020A, [IntPtr](($d -band 0xFFFF) -shl 16), $l) | Out-Null   # WM_MOUSEWHEEL
    Start-Sleep -Milliseconds 120
  }
}
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
function page { (Get-Content $settings | Where-Object { $_ -like 'page=*' }) -join '' }
function start-brim($page) {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 1500
  ((Get-Content $backup) | Where-Object { $_ -notlike 'page=*' -and $_ -notlike 'toast_style=*' -and $_ -notlike 'lyrics_view=*' }) + "page=$page" + 'toast_style=bell' + 'lyrics_view=0' | Set-Content $settings
  $env:BRIM_LOG = '1'; $script:proc = Start-Process $Exe -PassThru; Remove-Item Env:BRIM_LOG
  # A Brim that was only just killed can still hold its single-instance lock; wait for the window.
  for ($i = 0; $i -lt 40 -and [H]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  Start-Sleep -Seconds 5
}
function open-panel { point 350 12; Start-Sleep -Milliseconds 400; point 350 14; Start-Sleep -Seconds 1.5 }
# Window DIPs (700 wide, centre 350). The tabs sit in a row centred at y 153 in the order Media,
# Focus, Water, Shelf, To-do, Notifications: icons 26 wide, 4 apart, and the current tab open by its
# name (Segoe UI Variable semibold 11.5) plus 6. The row is centred, so it moves with the current page.
$names = 'Media', 'Focus', 'Water', 'Shelf', 'To-do', 'Notifications'
$tab = @{ media = 0; focus = 1; water = 2; shelf = 3; todo = 4; notifications = 5 }
$measure = [Drawing.Graphics]::FromImage((New-Object Drawing.Bitmap 1, 1))
$font = New-Object Drawing.Font 'Segoe UI Semibold', 11.5, ([Drawing.GraphicsUnit]::Pixel)
function name-w($i) { $measure.MeasureString($names[$i], $font, 1000, [Drawing.StringFormat]::GenericTypographic).Width + 6 }
# The centre of tab $i's icon while page $on is open.
function tab-x($i) { $extra = name-w $script:on; $left = 350 - (6 * 26 + 5 * 4 + $extra) / 2; $left + 13 + 30 * $i + $(if ($i -gt $script:on) { $extra } else { 0 }) }
function click-tab($i) { $x = tab-x $i; press $x 153; $script:on = $i }
$script:on = 0
$cursor = New-Object H+POINT; [H]::GetCursorPos([ref]$cursor) | Out-Null
Copy-Item $settings $backup -Force
try {
  if ($Baseline) {
    foreach ($i in $Pages) { start-brim $i; open-panel; point 470 60; Start-Sleep -Milliseconds 600; shot "base-$i" }
  } else {
    start-brim 0; open-panel
    point 470 60; Start-Sleep -Milliseconds 500; shot '1-media'
    point (tab-x $tab.notifications) 153; Start-Sleep -Milliseconds 500; shot '2-hover-notifications'
    click-tab $tab.notifications; Start-Sleep -Milliseconds 60; shot '3-sliding'
    Start-Sleep -Milliseconds 700; shot '4-notifications'; "  after Notifications: $(page)"
    click-tab $tab.shelf; Start-Sleep -Milliseconds 700; shot '5-shelf'; "  after Shelf: $(page)"
    wheel 300 20 -1; Start-Sleep -Milliseconds 700; shot '6-wheeled'; "  after a wheel notch: $(page)"
    $script:on = [int]((page) -replace 'page=', '')
    click-tab $tab.media; Start-Sleep -Milliseconds 700; shot '7-media'; "  after Media: $(page)"
    if ($Arrows) {
      function key($vk) { [H]::keybd_event($vk, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 60; [H]::keybd_event($vk, 0, 2, [IntPtr]::Zero); Start-Sleep -Milliseconds 700 }
      $fails = 0
      function expect($what, $want) { $got = page; if ($got -eq "page=$want") { "  ok   $what ($got)" } else { "  FAIL $what (wanted page=$want, got $got)"; $script:fails++ } }
      point 470 60; Start-Sleep -Milliseconds 500
      key 0x27; shot '8-right'; expect 'Right goes to the next page' 1
      key 0x25; expect 'Left comes back' 0
      key 0x25; shot '9-left-wraps'
      $wrapped = [int]((page) -replace 'page=', '')
      if ($wrapped -gt 1) { "  ok   Left from the first page wraps round (page=$wrapped)" } else { "  FAIL Left from the first page should wrap to the last (page=$wrapped)"; $fails++ }
      point 400 900; Start-Sleep -Seconds 2
      $before = page; key 0x27
      if ((page) -eq $before) { "  ok   with the panel closed, Right leaves the page alone ($before)" } else { "  FAIL Right changed the page with the panel closed ($before to $(page))"; $fails++ }
      if ($fails) { "$fails arrow check(s) FAILED" } else { 'arrow checks: all passed' }
    }
  }
} finally {
  [H]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force; Remove-Item $backup
}
