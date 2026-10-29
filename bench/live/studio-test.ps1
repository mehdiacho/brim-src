# The notch studio. Backs up settings.txt and starts Brim with a custom shape (20 wider, 6 taller,
# a 4 DIP corner, ears) and three modules (CPU & RAM on the left, the stopwatch at 12:34 and the
# network speed on the right), on the Studio page, with new notifications under a bell so none can
# cover the panel. Then: shoot the resting bar, open the panel on the Shape view, make the bar
# taller and squarer from the steppers, switch to the Modules view, start the stopwatch, and shoot
# the resting bar again once the panel has closed. Prints what settings.txt saved.
# With -Modules it instead sweeps the newer modules (GPU, battery, now playing, microphone,
# clipboard, dock) two at a time through the left and the right slot, shooting the resting bar
# each time (studio\modules\<pair>-<slot>.png), then shoots page 2 of the Modules view and the
# clipboard's list after one test copy. The clipboard is put back as it was.
# With -Mascot it shoots the resting bar with the mascot on, once with GPU on the left (the bar
# shows the module, no mascot) and once with no module (the mascot shows), in studio\mascot\.
# Messages go to Brim's window only; the cursor is put back where it was, and settings.txt is restored.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [switch]$Modules, [switch]$Mascot)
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
$out = Join-Path $PSScriptRoot 'studio'; New-Item -ItemType Directory -Force $out | Out-Null
function brim { $h = [H]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw "no Brim window (exited: $($script:proc.HasExited), code $($script:proc.ExitCode))" }; $h }
function wrect { $r = New-Object H+RECT; [H]::GetWindowRect((brim), [ref]$r) | Out-Null; $r }
function shot($name) {
  $r = wrect; $w = [int](700 * $scale); $h = [int](180 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $out "$name.png")); $b.Dispose()
}
function lpar($x, $y) { [IntPtr](([int]($y * $scale) -shl 16) -bor ([int]($x * $scale) -band 0xFFFF)) }
function screen($x, $y) { $r = wrect; @(($r.L + [int]($x * $scale)), ($r.T + [int]($y * $scale))) }
function point($x, $y) {
  $p = screen $x $y; [H]::SetCursorPos($p[0], $p[1]) | Out-Null
  [H]::PostMessageW((brim), 0x0200, [IntPtr]0, (lpar $x $y)) | Out-Null   # WM_MOUSEMOVE
  [H]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero)   # MOUSEEVENTF_MOVE
}
# Away from the notch, well below the window, so the panel closes and the resting bar shows.
function away { $p = screen 350 400; [H]::SetCursorPos($p[0], $p[1]) | Out-Null; [H]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero) }
# The panel is up when the Studio title is lit white at the top left: a closed panel must never
# take a click.
function panel-up {
  $p = screen $cl 12; $b = New-Object Drawing.Bitmap ([int](40 * $scale)), ([int](16 * $scale)); $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen($p[0], $p[1], 0, 0, $b.Size); $g.Dispose()
  $lit = 0; for ($x = 0; $x -lt $b.Width; $x++) { for ($y = 0; $y -lt $b.Height; $y++) { $c = $b.GetPixel($x, $y); if ($c.R -gt 200 -and $c.G -gt 200 -and $c.B -gt 200) { $lit++ } } }
  $b.Dispose(); $lit -ge 20
}
function press($x, $y) {
  point $x $y; Start-Sleep -Milliseconds 150
  if (-not (panel-up)) { throw "panel not showing; no click at $x,$y" }
  [H]::PostMessageW((brim), 0x0201, [IntPtr]1, (lpar $x $y)) | Out-Null   # WM_LBUTTONDOWN
  [H]::PostMessageW((brim), 0x0202, [IntPtr]0, (lpar $x $y)) | Out-Null   # WM_LBUTTONUP
  Start-Sleep -Milliseconds 400
}
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
$ours = 'mascot', 'page', 'toast_style', 'lyrics_view', 'shape', 'ears', 'bar_width', 'bar_height', 'corner', 'modules', 'mod.', 'notch_edge', 'notch_x', 'minimal'
function saved { Get-Content $settings | Where-Object { $_ -match '^(bar_width|bar_height|corner|shape|ears|modules|mod\.stopwatch|mod\.weather)' } }
function start-brim([string]$mods = 'system:left,stopwatch:right,network:right', [string[]]$extra = @(), [string]$mascot = '0') {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 1500
  $keep = (Get-Content $backup) | Where-Object { $line = $_; -not ($ours | Where-Object { $line.StartsWith($_) }) }
  $keep + "mascot=$mascot" + 'page=6' + 'toast_style=bell' + 'lyrics_view=0' + 'shape=pill' + 'ears=1' + 'bar_width=20' + 'bar_height=6' + 'corner=4' + 'notch_edge=top' + 'notch_x=0' + 'minimal=0' +
    "modules=$mods" + 'mod.stopwatch.banked=754000' + 'mod.stopwatch.since=0' + 'mod.weather.place=' + $extra | Set-Content $settings
  $script:proc = Start-Process $Exe -PassThru
  for ($i = 0; $i -lt 40 -and [H]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  Start-Sleep -Seconds 5
}
function open-panel { point 350 12; Start-Sleep -Milliseconds 400; point 350 14; Start-Sleep -Seconds 1.5 }
# Window DIPs (700 wide, centre 350). With the bar 20 wider the panel is 520, so its content runs
# from 126 to 574.
$cl = 350 - 520 / 2 + 36; $cr = 350 + 520 / 2 - 36
$measure = [Drawing.Graphics]::FromImage((New-Object Drawing.Bitmap 1, 1))
$title = New-Object Drawing.Font 'Segoe UI Semibold', 15, ([Drawing.GraphicsUnit]::Pixel)
$label = New-Object Drawing.Font 'Segoe UI Semibold', 11.5, ([Drawing.GraphicsUnit]::Pixel)
function w($s, $f) { $measure.MeasureString($s, $f, 1000, [Drawing.StringFormat]::GenericTypographic).Width }
$shapeChip = $cl + (w 'Studio' $title) + 12; $modulesChip = $shapeChip + (w 'Shape' $label) + 22 + 6
$colW = ($cr - $cl - 16) / 2
$cursor = New-Object H+POINT; [H]::GetCursorPos([ref]$cursor) | Out-Null
Copy-Item $settings $backup -Force
if ($Mascot) {
  $out = Join-Path $PSScriptRoot 'studio\mascot'; New-Item -ItemType Directory -Force $out | Out-Null
  try {
    start-brim 'gpu:left' @() '1'; away; Start-Sleep -Seconds 3; shot 'mascot-with-module'
    start-brim '' @() '1'; away; Start-Sleep -Seconds 3; shot 'mascot-no-module'
  } finally {
    [H]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
    Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
    Copy-Item $backup $settings -Force; Remove-Item $backup
  }
  return
}
if ($Modules) {
  $out = Join-Path $PSScriptRoot 'studio\modules'; New-Item -ItemType Directory -Force $out | Out-Null
  $dock = 'mod.dock.items=C:\Windows\notepad.exe;C:\Windows\explorer.exe;' + $env:USERPROFILE + '\Downloads'
  $clip = Get-Clipboard -Raw
  try {
    foreach ($pair in @('gpu,battery', 'media,mic', 'clipboard,dock')) {
      foreach ($slot in 'left', 'right') {
        $mods = ($pair -split ',' | ForEach-Object { "${_}:$slot" }) -join ','
        start-brim $mods @($dock); away; Start-Sleep -Seconds 3
        shot "$($pair -replace ',', '+')-$slot"
        "  $mods -> $((Get-Content $settings | Where-Object { $_ -match '^modules=' }))"
      }
    }
    # Brim is still running with the clipboard and the dock on the right: one test copy, then
    # page 2 of the Modules view and the clipboard's list.
    Set-Clipboard -Value 'Brim studio test copy'; Start-Sleep -Milliseconds 800
    away; Start-Sleep -Seconds 2; shot 'clipboard-one-copy'
    open-panel; Start-Sleep -Milliseconds 500
    press ($modulesChip + 30) 21
    $pageChip = $modulesChip + (w 'Modules' $label) + 22 + 6
    press ($pageChip + 20) 21; point ($cr - 20) 145; Start-Sleep -Milliseconds 600; shot 'modules-page-2'
    # Clipboard is fourth on page 2 (row 2, right column); its list button sits before the slot chip.
    press ($cl + $colW + 16 + $colW - 50 - 6 - 11) (38 + 34 + 17); point ($cr - 20) 145; Start-Sleep -Milliseconds 600; shot 'clipboard-list'
  } finally {
    if ($clip) { Set-Clipboard -Value $clip }
    [H]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
    Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
    Copy-Item $backup $settings -Force; Remove-Item $backup
  }
  return
}
try {
  start-brim
  away; Start-Sleep -Seconds 2; shot '1-resting'
  open-panel; Start-Sleep -Milliseconds 500; shot '2-shape-view'
  press ($cl + 224 + 85) 100; press ($cl + 224 + 85) 100           # Height + twice: 6 -> 10
  press ($cl + 56 + 85) 130; press ($cl + 56 + 85) 130             # Corners + twice: 4 -> 6
  point ($cr - 20) 60; Start-Sleep -Milliseconds 700; shot '3-taller-squarer'
  "  after the steppers:"; saved | ForEach-Object { "    $_" }
  press ($modulesChip + 30) 21; point ($cr - 20) 145; Start-Sleep -Milliseconds 600; shot '4-modules-view'
  press ($cl + $colW - 50 - 6 - 37) (38 + 17)                       # the stopwatch's play button
  Start-Sleep -Seconds 2.2; shot '5-stopwatch-running'
  # Weather on (Off -> Left) asks for a place straight away; type one and press Enter.
  press ($cl + $colW - 25) (38 + 2 * 34 + 17); Start-Sleep -Milliseconds 400; shot '6-weather-field'
  foreach ($c in [char[]]'Lyon') { [H]::PostMessageW((brim), 0x0102, [IntPtr][int]$c, [IntPtr]0) | Out-Null; Start-Sleep -Milliseconds 60 }   # WM_CHAR
  [H]::PostMessageW((brim), 0x0100, [IntPtr]0x0D, [IntPtr]0) | Out-Null   # WM_KEYDOWN Enter
  point ($cr - 20) 145; Start-Sleep -Seconds 5; shot '7-weather-on'
  away; Start-Sleep -Seconds 2; shot '8-resting-after'
  "  at the end:"; saved | ForEach-Object { "    $_" }
} finally {
  [H]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force; Remove-Item $backup
}
