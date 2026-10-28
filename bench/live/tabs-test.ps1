# The page tabs along the open panel's bottom edge. Backs up settings.txt and opens Brim on the Media
# page with new notifications under a bell, so none can cover the panel; no click is sent unless the
# panel is showing. Then: shoot the panel on Media (its tab open with its name), hover the
# Notifications tab, click it (straight there, no stepping through; shot mid-slide too), click the
# Shelf tab, wheel one notch (paging still works) and click Media again. `-Baseline` only shoots each page in turn, for a build without tabs.
# Messages go to Brim's window only; the cursor is put back where it was, and settings.txt is restored.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [switch]$Baseline, [int[]]$Pages = 0..6)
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
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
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
# What Brim has drawn: its page, any OSD over the panel, and every clickable rectangle in window
# DIPs, from the line it logs for WM_DUMP_HITS (BRIM_LOG on).
function hits {
  $from = @(Get-Content $log).Count
  [H]::PostMessageW((brim), 0x8028, [IntPtr]0, [IntPtr]0) | Out-Null   # WM_DUMP_HITS
  for ($i = 0; $i -lt 20; $i++) {
    Start-Sleep -Milliseconds 100
    $line = Get-Content $log | Select-Object -Skip $from | Where-Object { $_ -match ' hits: ' } | Select-Object -Last 1
    if ($line) { break }
  }
  if (-not $line) { throw 'Brim logged no hits (is BRIM_LOG on?)' }
  $m = [regex]::Match($line, 'hits: page=(\S+) osd=(\S+) ?(.*)$')
  $list = foreach ($t in ($m.Groups[3].Value -split ' ' | Where-Object { $_ })) {
    $name, $box = $t -split '@'; $n = [double[]]($box -split ',')
    [pscustomobject]@{ Name = $name; L = $n[0]; T = $n[1]; R = $n[2]; B = $n[3] }
  }
  [pscustomobject]@{ Page = $m.Groups[1].Value; Osd = $m.Groups[2].Value; List = @($list) }
}
# The tabs Brim drew, in order: as many as it has pages, wherever the current page puts them.
function tabs { @((hits).List | Where-Object { $_.Name -match '^Page\(\d+\)$' } | Sort-Object { [int]($_.Name -replace '\D', '') }) }
# The centre of tab $i's hit rectangle.
function tab-at($i) {
  $t = (hits).List | Where-Object { $_.Name -eq "Page($i)" } | Select-Object -Last 1
  if (-not $t) { throw "no tab $i drawn; no click" }
  @((($t.L + $t.R) / 2), (($t.T + $t.B) / 2))
}
# Refuses unless nothing covers the panel and the topmost hit under the point is `$expect`: a
# notification over it, or a closed panel, must never take a click.
function must-be($x, $y, $expect) {
  $h = hits
  if ($h.Osd -ne 'None') { throw "an OSD ($($h.Osd)) covers the panel; no click at $x,$y" }
  $under = $h.List | Where-Object { $x -ge $_.L -and $x -le $_.R -and $y -ge $_.T -and $y -le $_.B } | Select-Object -Last 1
  if (-not $under -or $under.Name -ne $expect) { throw "at $x,$y is $(if ($under) { $under.Name } else { 'nothing' }), not $expect; no click" }
}
# Down and up back to back: the button isn't really held, so a real move between them drops the press.
function press($x, $y, $expect) {
  point $x $y; Start-Sleep -Milliseconds 150
  must-be $x $y $expect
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
$data = "$env:LOCALAPPDATA\Brim"; $log = "$data\brim.log"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
function stop-brim { $p = Get-Process brim -ErrorAction SilentlyContinue; $p | Stop-Process -Force; $p | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue }
function page { (Get-Content $settings | Where-Object { $_ -like 'page=*' }) -join '' }
function start-brim($page) {
  stop-brim
  ((Get-Content $backup) | Where-Object { $_ -notlike 'page=*' -and $_ -notlike 'toast_style=*' -and $_ -notlike 'lyrics_view=*' }) + "page=$page" + 'toast_style=bell' + 'lyrics_view=0' | Set-Content $settings
  $env:BRIM_LOG = '1'; $script:proc = Start-Process $Exe -PassThru; Remove-Item Env:BRIM_LOG
  # A Brim that was only just killed can still hold its single-instance lock; wait for the window.
  for ($i = 0; $i -lt 100 -and [H]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  Start-Sleep -Seconds 5
}
function open-panel { point 350 12; Start-Sleep -Milliseconds 400; point 350 14; Start-Sleep -Seconds 1.5 }
# Tabs in Brim's page order (app.rs PAGES); Notifications is the History page. Where each tab sits is
# read from Brim's hit list, since the row is centred and moves with the open page and its count.
$tab = @{ media = 0; focus = 1; water = 2; shelf = 3; todo = 4; notifications = 5 }
function click-tab($i) { $p = tab-at $i; press $p[0] $p[1] "Page($i)" }
$cursor = New-Object H+POINT; [H]::GetCursorPos([ref]$cursor) | Out-Null
Copy-Item $settings $backup -Force
try {
  if ($Baseline) {
    foreach ($i in $Pages) { start-brim $i; open-panel; point 470 60; Start-Sleep -Milliseconds 600; shot "base-$i" }
  } else {
    start-brim 0; open-panel
    "  tabs drawn: $(@(tabs).Count)"
    point 470 60; Start-Sleep -Milliseconds 500; shot '1-media'
    $p = tab-at $tab.notifications; point $p[0] $p[1]; Start-Sleep -Milliseconds 500; shot '2-hover-notifications'
    click-tab $tab.notifications; Start-Sleep -Milliseconds 60; shot '3-sliding'
    Start-Sleep -Milliseconds 700; shot '4-notifications'; "  after Notifications: $(page)"
    click-tab $tab.shelf; Start-Sleep -Milliseconds 700; shot '5-shelf'; "  after Shelf: $(page)"
    wheel 300 20 -1; Start-Sleep -Milliseconds 700; shot '6-wheeled'; "  after a wheel notch: $(page)"
    click-tab $tab.media; Start-Sleep -Milliseconds 700; shot '7-media'; "  after Media: $(page)"
  }
} finally {
  [H]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  stop-brim
  Copy-Item $backup $settings -Force; Remove-Item $backup
}
