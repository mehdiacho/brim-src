# Look and polish (#30, #51), three parts, each picked with -Parts:
# - shelf: the shelf on the half-sun while a file is dragged over it and after the drop, first
#   empty (the drop zone), then with seven tiles (the strip's outline, the end tiles tucked into the
#   dome's corners); the same with tiles on the pill, to compare. Uses dragtest.ps1 for the drag.
# - edge: the see-through notch's edge cue over a button in blue, white and a dark grey (pill), and
#   blue on the half-sun. Runs with BRIM_LOG and wanders over the notch, so the log gets probe timings.
# - bell: one test notification, then the open panel on Media with the dot on the Notifications tab;
#   wheel to Notifications and back, and the dot is gone. On the pill and the half-sun.
# Backs up settings.txt, shelf.txt and history.bin and puts them back; removes the test files, the
# test app ID and its toasts. Messages go to Brim's window only; the cursor is put back.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [string[]]$Parts = @('shelf', 'edge', 'bell'))
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class L {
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
[L]::SetProcessDPIAware() | Out-Null
$scale = 1.5
$out = Join-Path $PSScriptRoot 'look'
New-Item $out -ItemType Directory -Force | Out-Null
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"
$backup = Join-Path $PSScriptRoot 'look-backup'
$kept = @('settings.txt', 'shelf.txt', 'history.bin')
$files = Join-Path $env:TEMP 'brim-look-files'
$test = 'Test.LookBell'
$aumKey = "HKCU:\Software\Classes\AppUserModelId\$test"

function brim { $h = [L]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function wrect { $r = New-Object L+RECT; [L]::GetWindowRect((brim), [ref]$r) | Out-Null; $r }
function shot-window($name) {
  $r = wrect; $w = $r.R - $r.L; $h = [int](200 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $out "$name.png")); $b.Dispose()
}
function shot-top($name) {
  $b = New-Object Drawing.Bitmap 900, 250; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen(830, 0, 0, 0, $b.Size); $g.Dispose(); $b.Save((Join-Path $out "$name.png")); $b.Dispose()
}
function lpar($x, $y) { [IntPtr](([int]($y * $scale) -shl 16) -bor ([int]($x * $scale) -band 0xFFFF)) }
function screen($x, $y) { $r = wrect; @(($r.L + [int]($x * $scale)), ($r.T + [int]($y * $scale))) }
function cx { $r = wrect; ($r.R - $r.L) / $scale / 2 }
function point($x, $y) {
  $p = screen $x $y; [L]::SetCursorPos($p[0], $p[1]) | Out-Null
  [L]::PostMessageW((brim), 0x0200, [IntPtr]0, (lpar $x $y)) | Out-Null   # WM_MOUSEMOVE
  [L]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero)   # a real move of no distance, so the panel stays open
}
function wheel($x, $y, $notches) {
  point $x $y; Start-Sleep -Milliseconds 100
  $p = screen $x $y; $l = [IntPtr](($p[1] -shl 16) -bor ($p[0] -band 0xFFFF))
  $d = if ($notches -lt 0) { -120 } else { 120 }
  for ($i = 0; $i -lt [math]::Abs($notches); $i++) {
    [L]::PostMessageW((brim), 0x020A, [IntPtr](($d -band 0xFFFF) -shl 16), $l) | Out-Null   # WM_MOUSEWHEEL
    Start-Sleep -Milliseconds 150
  }
}
# Wheel a notch at a time until page `$to`, turning round when the pages stop moving.
function to-page($x, $to) {
  $dir = -1
  for ($i = 0; $i -lt 16 -and (page) -ne $to; $i++) {
    $before = page; wheel $x 20 $dir; Start-Sleep -Milliseconds 450
    if ((page) -eq $before) { $dir = -$dir }
  }
}
function page { [int](((Get-Content $settings | Where-Object { $_ -like 'page=*' }) -join '') -replace 'page=', '') }

# Kill Brim and wait until it's gone, window and all.
function stop-brim {
  $p = Get-Process brim -ErrorAction SilentlyContinue
  $p | Stop-Process -Force
  $p | Wait-Process -Timeout 20 -ErrorAction SilentlyContinue
  for ($i = 0; $i -lt 40 -and [L]::FindWindowW('BrimWindow', [NullString]::Value) -ne [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  Start-Sleep -Milliseconds 500
}
# Brim with the kept settings plus `$extra` (key=value lines), on top, opening on hover.
function start-brim([string[]]$extra, [switch]$Log) {
  stop-brim
  $keys = @('page', 'shape', 'ears', 'minimal', 'toast_style', 'notch_edge', 'notch_x', 'open_on', 'keep_history', 'lyrics_view') + ($extra | ForEach-Object { ($_ -split '=')[0] })
  $keep = (Get-Content "$backup\settings.txt") | Where-Object { $k = ($_ -split '=')[0]; $keys -notcontains $k }
  $base = @('page=0', 'ears=0', 'minimal=0', 'toast_style=bell', 'notch_edge=top', 'notch_x=0', 'open_on=hover', 'keep_history=1', 'lyrics_view=0')
  $base = $base | Where-Object { $k = ($_ -split '=')[0]; -not ($extra | Where-Object { $_ -like "$k=*" }) }
  $keep + $base + $extra | Set-Content $settings
  if ($Log) { $env:BRIM_LOG = '1' }
  Start-Process $Exe | Out-Null
  Remove-Item Env:BRIM_LOG -ErrorAction SilentlyContinue
  # A Brim only just killed can hold the single-instance lock for a while: start again until a window shows.
  for ($try = 0; $try -lt 3; $try++) {
    for ($i = 0; $i -lt 40 -and [L]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
    if ([L]::FindWindowW('BrimWindow', [NullString]::Value) -ne [IntPtr]::Zero) { break }
    if ($Log) { $env:BRIM_LOG = '1' }
    Start-Process $Exe | Out-Null
    Remove-Item Env:BRIM_LOG -ErrorAction SilentlyContinue
  }
  if ([L]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero) { throw 'Brim never showed its window' }
  Start-Sleep -Seconds 4
}
function drag($file, $name) {
  & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'dragtest.ps1') -File $file -Name $name | Out-Host
  Get-ChildItem $PSScriptRoot -Filter "$name-*.png" | Move-Item -Destination $out -Force
}

$cursor = New-Object L+POINT; [L]::GetCursorPos([ref]$cursor) | Out-Null
Remove-Item $backup -Recurse -Force -ErrorAction SilentlyContinue
New-Item $backup -ItemType Directory | Out-Null
foreach ($f in $kept) { if (Test-Path "$data\$f") { Copy-Item "$data\$f" "$backup\$f" } }
try {
  if ($Parts -contains 'shelf') {
    New-Item $files -ItemType Directory -Force | Out-Null
    $names = 'Brief.txt', 'Invoice March.txt', 'notes.txt', 'Itinerary.txt', 'todo later.txt', 'Recipe.txt', 'Long name that wraps.txt', 'Dropped in.txt'
    $paths = foreach ($n in $names) { $p = Join-Path $files $n; Set-Content $p "Brim look test: $n"; $p }
    # Empty shelf on the half-sun: the drop zone, then one tile.
    stop-brim
    Remove-Item "$data\shelf.txt" -ErrorAction SilentlyContinue
    start-brim @('shape=sun', 'page=3')
    drag $paths[7] 'shelf-sun-empty'
    # Seven tiles: the strip's outline while dragging, then eight after the drop.
    foreach ($s in @('sun', 'pill')) {
      stop-brim
      ($paths[0..6] | ForEach-Object { "item=$_" }) | Set-Content "$data\shelf.txt"
      start-brim @("shape=$s", 'page=3')
      drag $paths[7] "shelf-$s-tiles"
    }
  }
  if ($Parts -contains 'edge') {
    $looks = @(@('pill', '0,120,215', 'blue'), @('pill', '255,255,255', 'white'), @('pill', '32,32,32', 'dark'), @('sun', '0,120,215', 'blue'))
    foreach ($l in $looks) {
      start-brim @("shape=$($l[0])") -Log
      [L]::SetCursorPos(400, 900) | Out-Null
      Start-Process powershell -ArgumentList '-NoProfile', '-WindowStyle', 'Hidden', '-File', "$PSScriptRoot\button-under.ps1", '-Seconds', '9', '-Color', $l[1]
      Start-Sleep -Milliseconds 2500
      shot-top "edge-$($l[0])-$($l[2])-rest"
      for ($i = 0; $i -lt 20; $i++) { [L]::SetCursorPos(1240 + $i * 4, 30 - $i) | Out-Null; Start-Sleep -Milliseconds 40 }
      Start-Sleep -Milliseconds 700
      shot-top "edge-$($l[0])-$($l[2])"
      [L]::SetCursorPos(400, 900) | Out-Null; Start-Sleep -Milliseconds 6500
      stop-brim
      "  edge $($l -join ' '):"; Get-Content "$data\brim.log" -Tail 400 | Select-String 'probes' | Select-Object -Last 3 | Out-Host
    }
  }
  if ($Parts -contains 'bell') {
    [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
    [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
    New-Item $aumKey -Force | Out-Null
    Set-ItemProperty $aumKey DisplayName 'Look test'
    foreach ($s in @('pill', 'sun')) {
      start-brim @("shape=$s", 'page=0')
      $d = New-Object Windows.Data.Xml.Dom.XmlDocument
      $d.LoadXml("<toast><visual><binding template=`"ToastGeneric`"><text>Unread dot</text><text>Look test on the $s</text></binding></visual></toast>")
      $t = New-Object Windows.UI.Notifications.ToastNotification $d; $t.Tag = "dot-$s"; $t.Group = 'test'
      [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($test).Show($t)
      Start-Sleep -Seconds 10
      $c = cx
      point $c 12; Start-Sleep -Milliseconds 400; point $c 14; Start-Sleep -Seconds 1.5
      point ($c + 120) 60; Start-Sleep -Milliseconds 600
      shot-window "bell-$s-unread"
      to-page $c 5
      "  $s on page $(page)"
      Start-Sleep -Milliseconds 800; shot-window "bell-$s-notifications"
      to-page $c 0
      "  $s back on page $(page)"
      point ($c + 120) 60; Start-Sleep -Milliseconds 800
      shot-window "bell-$s-read"
    }
  }
} finally {
  [L]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  stop-brim
  foreach ($f in $kept) {
    if (Test-Path "$backup\$f") { Copy-Item "$backup\$f" "$data\$f" -Force } else { Remove-Item "$data\$f" -ErrorAction SilentlyContinue }
  }
  Remove-Item $backup -Recurse -Force
  Remove-Item $files -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item $aumKey -Recurse -Force -ErrorAction SilentlyContinue
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
}
"shots in $out"
