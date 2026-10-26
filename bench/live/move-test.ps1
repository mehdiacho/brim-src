# Moving the notch along the top edge (roadmap section 5, first stage).
# - Triple-click an empty spot of the open panel and hold: after about 2 s move mode starts and the
#   panel closes. Before that it hasn't.
# - Dragging right moves the window by the same amount and saves notch_x; letting go ends it.
# - Dragging back to near the middle snaps to the middle; far to the side, the open panel still fits.
# - A restart puts the notch back where it was left.
# - A short triple click (let go before 2 s) doesn't start it.
# Clicks and drags are posted only to BrimWindow; the cursor waits at the top edge. Restores
# settings.txt.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe')
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class M {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out P p);
  [StructLayout(LayoutKind.Sequential)] public struct P { public int x, y; }
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int l, t, r, b; }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern int GetWindowRgnBox(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
}
'@
[M]::SetProcessDPIAware() | Out-Null
$settings = "$env:LOCALAPPDATA\Brim\settings.txt"
$original = Get-Content $settings -Raw
$cur = New-Object M+P; [M]::GetCursorPos([ref]$cur) | Out-Null
$out = "$PSScriptRoot\move"; New-Item -ItemType Directory $out -Force | Out-Null
$script:fails = 0
$monW = [M]::GetSystemMetrics(0)
function brim { $h = [M]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function win { $w = New-Object M+RECT; [M]::GetWindowRect((brim), [ref]$w) | Out-Null; $w }
function tall { $r = New-Object M+RECT; [M]::GetWindowRgnBox((brim), [ref]$r) | Out-Null; [Math]::Max(0, $r.b) }
function check($what, $ok) { if ($ok) { "  ok   $what" } else { "  FAIL $what"; $script:fails++ } }
function saved { $m = [regex]::Match((Get-Content $settings -Raw), '(?m)^notch_x=(.*)$'); if ($m.Success) { [double]$m.Groups[1].Value } else { $null } }
function shot($name) {
  $w = win; $b = New-Object Drawing.Bitmap ($w.r - $w.l), 200; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen($w.l, 0, 0, 0, $b.Size); $b.Save("$out\$name.png"); $g.Dispose()
}
# Posted to Brim at window-relative pixels.
function post($msg, $wp, $x, $y) {
  $l = [IntPtr](((([int]$y) -band 0xFFFF) -shl 16) -bor (([int]$x) -band 0xFFFF))
  [M]::PostMessageW((brim), $msg, [IntPtr]$wp, $l) | Out-Null
}
function launch {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  $script:proc = Start-Process $Exe -PassThru
  for ($i = 0; $i -lt 40 -and [M]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  if ($script:proc.HasExited) { throw "Brim exited at once (code $($script:proc.ExitCode))" }
  Start-Sleep -Milliseconds 2500
}
# Open the panel by pushing to the edge over the notch, then triple-click an empty corner of it
# and hold for $hold ms.
function triple($hold) {
  $w = win; $s = ($w.r - $w.l - $script:extraPx) / 700
  [M]::SetCursorPos([int](($w.l + $w.r - $script:extraPx) / 2), 0) | Out-Null; Start-Sleep -Milliseconds 900
  $script:px = [int]((350 - 230) * $s); $script:py = [int](158 * $s); $script:s = $s
  post 0x0201 1 $px $py; post 0x0202 0 $px $py; Start-Sleep -Milliseconds 120
  post 0x0201 1 $px $py; post 0x0202 0 $px $py; Start-Sleep -Milliseconds 120
  post 0x0201 1 $px $py; Start-Sleep -Milliseconds $hold
}
# Drag by $dx DIPs (still holding the third press) and let go.
function drag([double]$dx) {
  $x = $script:px + [int]($dx * $script:s)
  post 0x0200 1 $x $script:py; Start-Sleep -Milliseconds 300
  post 0x0202 0 $x $script:py; Start-Sleep -Milliseconds 600
}
try {
  $text = ($original -replace '(?m)^(open_on|notch_x|toast_style|together)=.*\r?\n', '') + "open_on=hover`ntoast_style=notch`ntogether=stacked`n"
  Set-Content $settings $text -NoNewline
  $script:extraPx = 0
  launch
  $w0 = win; $mid = [int](($w0.l + $w0.r) / 2)
  "  window at $($w0.l)..$($w0.r), screen $monW px wide"
  check "it starts in the middle ($mid vs $([int]($monW / 2)))" ([Math]::Abs($mid - $monW / 2) -le 1)

  "Short triple click:"
  triple 900
  post 0x0202 0 $script:px $script:py; Start-Sleep -Milliseconds 400
  check "let go before 2 s, the panel is still open ($(tall) px)" ((tall) -gt 100)
  [M]::SetCursorPos([int]($monW / 2), 700) | Out-Null; Start-Sleep -Milliseconds 1200

  "Triple click and hold:"
  triple 1200
  check "after 1.2 s the panel is still open ($(tall) px)" ((tall) -gt 100)
  Start-Sleep -Milliseconds 1300
  shot 'm1-move-mode'
  check "after 2.5 s move mode closed it ($(tall) px)" ((tall) -lt 60)
  drag 200
  $w1 = win
  shot 'm2-moved'
  $moved = $w1.l - $w0.l
  check "dragged 200 DIPs right, the window moved $moved px ($([int](200 * $s)) expected)" ([Math]::Abs($moved - 200 * $s) -le 2)
  $x = saved
  check "notch_x saved as $x ($([Math]::Round(200 * $s / $monW, 4)) expected)" ($x -ne $null -and [Math]::Abs($x - 200 * $s / $monW) -lt 0.002)
  [M]::SetCursorPos([int]($monW / 2), 700) | Out-Null; Start-Sleep -Milliseconds 1200
  check "after letting go the notch is at rest, not open ($(tall) px)" ((tall) -lt 60)

  "Snap back to the middle:"
  triple 2500
  drag -195
  $w2 = win
  check "5 DIPs from the middle it snaps there (window at $($w2.l), started at $($w0.l))" ($w2.l -eq $w0.l)
  check "notch_x saved as $(saved)" ((saved) -eq 0)
  [M]::SetCursorPos([int]($monW / 2), 700) | Out-Null; Start-Sleep -Milliseconds 1200

  "Far to the right:"
  triple 2500
  drag 3000
  $w3 = win
  shot 'm3-far-right'
  $c = $w3.l + 350 * $s
  $room = $monW - $c
  "  notch centre at $c, $room px from the right edge"
  check "the open panel still fits ($room px >= half the panel)" ($room -ge 250 * $s)
  check "but it got near the side ($room px < 400 DIPs)" ($room -lt 400 * $s)
  $x3 = saved

  "Restart:"
  launch
  $w4 = win
  check "it comes back where it was left (window at $($w4.l), was $($w3.l))" ([Math]::Abs($w4.l - $w3.l) -le 1)
  check "notch_x unchanged ($(saved))" ((saved) -eq $x3)
} finally {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 300
  Set-Content $settings $original -NoNewline
  [M]::SetCursorPos($cur.x, $cur.y) | Out-Null
}
if ($script:fails) { "$($script:fails) check(s) failed" } else { 'all checks passed' }
