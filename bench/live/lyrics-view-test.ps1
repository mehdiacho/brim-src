# The split lyrics view, on whatever is playing now (best with a song that has synced lyrics on
# LRCLIB). Backs up settings.txt and opens Brim on the Media page with the view off and new
# notifications under a bell, so none can cover the panel; no click is sent unless the panel is
# showing. Then: shoot the live notch (clock and record), open the panel, click the lyrics button
# (the microphone after Next; the panel widens and splits), watch the lines scroll, put the pointer on the
# column (the timing chips come in), wheel two notches ahead and wait for it to glide back, click
# the next line (the song jumps there), let the panel close (the live notch shows the sung line),
# and open it again to click the button and put the panel back. Messages go to Brim's window only; the cursor is put back where it
# was, and settings.txt is restored.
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
  $r = wrect; $w = [int](700 * $scale); $h = [int](180 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $PSScriptRoot "lyrics-$name.png")); $b.Dispose()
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
# The panel is up when the Media tab's name (white, left of the tab row's middle) is there: a notification over it,
# or a closed panel, must never take a click.
function panel-up {
  $p = screen 268 147; $b = New-Object Drawing.Bitmap 45, 12; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen($p[0], $p[1], 0, 0, $b.Size); $g.Dispose()
  $lit = 0; for ($x = 0; $x -lt 45; $x++) { for ($y = 0; $y -lt 12; $y++) { $c = $b.GetPixel($x, $y); if ($c.R -gt 200 -and $c.G -gt 200 -and $c.B -gt 200) { $lit++ } } }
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
# Wheel notches over a window point (negative: down, ahead in the song). Wheel messages carry
# screen coordinates.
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
function view { (Get-Content $settings | Where-Object { $_ -like 'lyrics_view=*' }) -join '' }
# The lyrics button, checked by the setting it flips; retried twice if a press was still dropped.
function toggle($x, $y) {
  for ($try = 0; $try -lt 3; $try++) {
    $before = view; press $x $y
    if ((view) -ne $before) { "  $(view)$(if ($try) { " (took $($try + 1) tries)" })"; return }
  }
  "  button at $x changed nothing"
}
function start-brim {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  Start-Sleep -Seconds 6
}
# Window DIPs (700 wide, centre 350). The lyrics button is the microphone in the transport row, one
# place further out when the player offers repeat: 540,129 unsplit and 321,129 split (494 and 281
# without repeat, but that's where the repeat button sits when there is one, so they're never pressed:
# a player without repeat just fails the test with "changed nothing"). The lyrics column runs 352-624 with its middle at y 93 and
# the chips at its top right.
$cursor = New-Object H+POINT; [H]::GetCursorPos([ref]$cursor) | Out-Null
Copy-Item $settings $backup -Force
try {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  ((Get-Content $settings) | Where-Object { $_ -notlike 'page=*' -and $_ -notlike 'toast_style=*' -and $_ -notlike 'lyrics_view=*' }) + 'page=0' + 'toast_style=bell' + 'lyrics_view=0' | Set-Content $settings
  start-brim
  point 20 186; Start-Sleep -Seconds 1.5; shot '0-live'
  point 350 12; Start-Sleep -Milliseconds 400; point 350 14; Start-Sleep -Seconds 1.5
  point 470 60; Start-Sleep -Milliseconds 400; shot '1-unsplit'
  toggle 540 129; Start-Sleep -Milliseconds 150; shot '2-morph'
  Start-Sleep -Seconds 1.2; shot '3-split'
  point 480 93; Start-Sleep -Seconds 3; shot '4-chips-scrolled'
  wheel 480 93 -2; Start-Sleep -Milliseconds 500; shot '5-browsed'
  Start-Sleep -Seconds 3.5; shot '6-glided-back'
  press 480 127; Start-Sleep -Milliseconds 800; shot '7-seeked'
  point 20 186; Start-Sleep -Seconds 2; shot '8-lyric-pill'
  point 350 12; Start-Sleep -Milliseconds 400; point 350 14; Start-Sleep -Seconds 1.5
  toggle 321 129; Start-Sleep -Seconds 1.2; shot '9-unsplit-again'
} finally {
  [H]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force; Remove-Item $backup
}
"--- brim.log"
Get-Content "$data\brim.log" -Tail 60 | Select-String 'lyrics'
