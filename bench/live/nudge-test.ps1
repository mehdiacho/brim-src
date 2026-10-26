# The per-song lyric nudge, on whatever is playing now (it needs synced lyrics on LRCLIB). Backs up
# settings.txt and lyrics-offsets.txt and opens Brim on the Media page, with new notifications
# under a bell so none can cover the panel; no click is sent unless the panel is showing. Then: open the panel, put the
# pointer on the lyric line (the chips fade in), click + twice, − three times, the shift to reset it,
# then + twice and restart Brim to see the shift remembered. Messages go to Brim's window only; the
# cursor is put back where it was, and both files are restored.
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
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
}
'@
[H]::SetProcessDPIAware() | Out-Null
$scale = 1.5
function brim { $h = [H]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function wrect { $r = New-Object H+RECT; [H]::GetWindowRect((brim), [ref]$r) | Out-Null; $r }
function shot($name) {
  $r = wrect; $w = $r.R - $r.L; $h = [int](180 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $PSScriptRoot "nudge-$name.png")); $b.Dispose()
}
function lpar($x, $y) { [IntPtr](([int]($y * $scale) -shl 16) -bor ([int]($x * $scale) -band 0xFFFF)) }
function screen($x, $y) { $r = wrect; @(($r.L + [int]($x * $scale)), ($r.T + [int]($y * $scale))) }
function point($x, $y) {
  $p = screen $x $y; [H]::SetCursorPos($p[0], $p[1]) | Out-Null
  [H]::PostMessageW((brim), 0x0200, [IntPtr]0, (lpar $x $y)) | Out-Null   # WM_MOUSEMOVE
  # A real move of no distance, onto Brim where the cursor now is: posted messages aren't input,
  # and Brim closes the panel after 10 s without any.
  [H]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero)   # MOUSEEVENTF_MOVE
}
# The panel is up when its page dot (white) is there: a notification over it, or a closed panel,
# must never take a click meant for the chips.
function panel-up {
  $p = screen 319 150; $b = New-Object Drawing.Bitmap 18, 8; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen($p[0], $p[1], 0, 0, $b.Size); $g.Dispose()
  $lit = 0; for ($x = 0; $x -lt 18; $x++) { for ($y = 0; $y -lt 8; $y++) { $c = $b.GetPixel($x, $y); if ($c.R -gt 200 -and $c.G -gt 200 -and $c.B -gt 200) { $lit++ } } }
  $b.Dispose(); $lit -ge 6
}
# Down and up back to back: the button isn't really held, so a real mouse move between them would
# (rightly) make Brim drop the press.
function press($x, $y) {
  point $x $y; Start-Sleep -Milliseconds 150
  if (-not (panel-up)) { throw "panel not showing; no click at $x,$y" }
  [H]::PostMessageW((brim), 0x0201, [IntPtr]1, (lpar $x $y)) | Out-Null   # WM_LBUTTONDOWN
  [H]::PostMessageW((brim), 0x0202, [IntPtr]0, (lpar $x $y)) | Out-Null   # WM_LBUTTONUP
  Start-Sleep -Milliseconds 150
}
# A chip click, checked by the offsets file changing; retried twice if a press was still dropped.
function click($x, $y) {
  for ($try = 0; $try -lt 3; $try++) {
    $before = offsets; press $x $y
    if ((offsets) -ne $before) { if ($try) { "  (took $($try + 1) tries at $x)" }; return }
  }
  "  click at $x changed nothing"
}
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
$offsets = "$data\lyrics-offsets.txt"; $offBackup = Join-Path $PSScriptRoot 'lyrics-offsets.txt.bak'
$hadOffsets = Test-Path $offsets
function offsets { if (Test-Path $offsets) { "offsets: [" + ((Get-Content $offsets) -join ' | ') + "]" } else { 'offsets: (no file)' } }
function start-brim {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  Start-Sleep -Seconds 6
}
# Chip centres on the lyric row (DIPs, window 700 wide): − at 484, the shift at 520, + at 556; the
# line itself at 330.
$Y = 89
function open-on-line { $cx = ((wrect).R - (wrect).L) / $scale / 2; point $cx 12; Start-Sleep -Milliseconds 400; point $cx 14; Start-Sleep -Seconds 1.5; point 330 88; Start-Sleep -Milliseconds 600 }
$cursor = New-Object H+POINT; [H]::GetCursorPos([ref]$cursor) | Out-Null
Copy-Item $settings $backup -Force
if ($hadOffsets) { Copy-Item $offsets $offBackup -Force }
try {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  # Media page, unsplit; new notifications wait under a bell instead of covering the panel.
  ((Get-Content $settings) | Where-Object { $_ -notlike 'page=*' -and $_ -notlike 'toast_style=*' -and $_ -notlike 'lyrics_view=*' }) + 'page=0' + 'toast_style=bell' + 'lyrics_view=0' | Set-Content $settings
  if ($hadOffsets) { Remove-Item $offsets }
  start-brim
  $cx = ((wrect).R - (wrect).L) / $scale / 2
  point $cx 12; Start-Sleep -Milliseconds 400; point $cx 14; Start-Sleep -Seconds 1.5
  shot '1-open'
  point 330 88; Start-Sleep -Milliseconds 600; shot '2-chips'
  click 556 $Y; click 556 $Y; Start-Sleep -Milliseconds 200; shot '3-later'; offsets
  click 484 $Y; click 484 $Y; click 484 $Y; Start-Sleep -Milliseconds 200; shot '4-earlier'; offsets
  click 520 $Y; Start-Sleep -Milliseconds 200; shot '5-reset'; offsets
  Start-Sleep -Seconds 2; shot '6-dimmed'
  click 556 $Y; click 556 $Y; offsets
  start-brim; open-on-line; shot '7-remembered'
  click 520 $Y; offsets
} finally {
  [H]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force; Remove-Item $backup
  if ($hadOffsets) { Move-Item $offBackup $offsets -Force } else { Remove-Item $offsets -ErrorAction SilentlyContinue }
}
"--- brim.log"
Get-Content "$data\brim.log" -Tail 60 | Select-String 'lyrics'
