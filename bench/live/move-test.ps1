# Moving the notch along the edges (roadmap section 5).
# - Triple-click an empty spot of the open panel and hold: after about 2 s move mode starts and the
#   panel closes. Before that it hasn't.
# - Dragging along the top moves the window by the same amount and saves notch_x; letting go ends
#   it. Near the middle it snaps there; far to the side, the open panel still fits.
# - Dragging to the left, right and bottom edges moves the notch there, turned to face the edge,
#   and it opens there. The open panel on a side is turned too; on the bottom it grows upwards.
# - Dragged into a corner it becomes an island: a little way in from both sides, rounded all
#   round, opening out of its corner when the pointer is pushed against the screen's edge beside it.
# - A restart puts the notch back where it was left. Dragging back to the top puts it back.
# - A short triple click (let go before 2 s) doesn't start it.
# The cursor is only moved; clicks and drags are posted only to BrimWindow. Restores settings.txt.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe')
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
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
}
'@
[M]::SetProcessDPIAware() | Out-Null
$settings = "$env:LOCALAPPDATA\Brim\settings.txt"
$original = Get-Content $settings -Raw
$cur = New-Object M+P; [M]::GetCursorPos([ref]$cur) | Out-Null
$out = "$PSScriptRoot\move"; New-Item -ItemType Directory $out -Force | Out-Null
$script:fails = 0
$scr = [Windows.Forms.Screen]::PrimaryScreen
$monW = $scr.Bounds.Width; $monH = $scr.Bounds.Height; $work = $scr.WorkingArea
function brim { $h = [M]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function win { $w = New-Object M+RECT; [M]::GetWindowRect((brim), [ref]$w) | Out-Null; $w }
function rgn { $r = New-Object M+RECT; [M]::GetWindowRgnBox((brim), [ref]$r) | Out-Null; $r }
function check($what, $ok) { if ($ok) { "  ok   $what" } else { "  FAIL $what"; $script:fails++ } }
function saved($key) { $m = [regex]::Match((Get-Content $settings -Raw), "(?m)^$key=(.*?)\r?$"); if ($m.Success) { $m.Groups[1].Value } else { $null } }
function shot($name) {
  $w = win; $b = New-Object Drawing.Bitmap ($w.r - $w.l), ($w.b - $w.t); $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen($w.l, $w.t, 0, 0, $b.Size); $b.Save("$out\$name.png"); $g.Dispose()
}
# How deep the notch reaches into the screen from its edge, pixels (its window region).
function depth {
  $w = win; $r = rgn
  switch (saved 'notch_edge') {
    'left' { [Math]::Max(0, $r.r) } 'right' { [Math]::Max(0, ($w.r - $w.l) - $r.l) }
    { $_ -like 'bottom*' } { [Math]::Max(0, ($w.b - $w.t) - $r.t) } default { [Math]::Max(0, $r.b) }
  }
}
$s = 1.5
# A window-relative point, given in pixels, posted to Brim.
function post($msg, $wp, $x, $y) {
  $l = [IntPtr](((([int]$y) -band 0xFFFF) -shl 16) -bor (([int]$x) -band 0xFFFF))
  [M]::PostMessageW((brim), $msg, [IntPtr]$wp, $l) | Out-Null
}
# The same, at a screen point.
function post_at($msg, $wp, $x, $y) { $w = win; post $msg $wp ($x - $w.l) ($y - $w.t) }
# A point given in the notch's own frame (x along the edge, y away from it, DIPs; for the content
# on the bottom edge, y from the open panel's free side), in window pixels.
function spot($a, $d, $edge, [switch]$rim) {
  switch ($edge) {
    'left' { @(($d * $s), ((700 - $a) * $s)) } 'right' { @(((190 - $d) * $s), ($a * $s)) }
    'bottom' { if ($rim) { @(($a * $s), ((190 - $d) * $s)) } else { @(($a * $s), (($d + 190 - 164) * $s)) } }
    default { @(($a * $s), ($d * $s)) }
  }
}
function launch {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  $script:proc = Start-Process $Exe -PassThru
  for ($i = 0; $i -lt 40 -and [M]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  if ($script:proc.HasExited) { throw "Brim exited at once (code $($script:proc.ExitCode))" }
  Start-Sleep -Milliseconds 2500
}
function away { [M]::SetCursorPos([int]($monW / 2), [int]($monH / 2)) | Out-Null; Start-Sleep -Milliseconds 1200 }
# Open the panel (the pointer pushed against the notch's edge), then triple-click an empty corner
# of it and hold for $hold ms.
function triple($hold) {
  $edge = saved 'notch_edge'; if (-not $edge) { $edge = 'top' }
  push $edge; Start-Sleep -Milliseconds 900
  $p = spot 120 158 $edge
  if ($edge -like '*_*') {
    # An island has moved into its corner, so the open panel's content has moved with it.
    $r = rgn; $wd = ($r.r - $r.l) / $s
    $p = @(($r.l + (120 - (700 - $wd) / 2) * $s), $(if ($edge -like 'bottom*') { $r.t + 158 * $s } else { 158 * $s }))
  }
  $script:px = [int]$p[0]; $script:py = [int]$p[1]
  post 0x0201 1 $px $py; post 0x0202 0 $px $py; Start-Sleep -Milliseconds 120
  post 0x0201 1 $px $py; post 0x0202 0 $px $py; Start-Sleep -Milliseconds 120
  post 0x0201 1 $px $py; Start-Sleep -Milliseconds $hold
}
# The pointer on the notch's middle, against its edge (the window's last pixel that way).
# An island's edge push is at the screen's edge beside it.
function push($edge) {
  $w = win; $c = spot 350 0.3 $edge -rim
  if ($edge -like '*_*') {
    $x = if ($edge -like '*left') { $w.l + 30 } else { $w.r - 30 }
    $y = if ($edge -like 'top*') { $scr.Bounds.Top } else { $scr.Bounds.Bottom - 1 }
    [M]::SetCursorPos($x, $y) | Out-Null; return
  }
  [M]::SetCursorPos($w.l + [int][Math]::Floor($c[0]), $w.t + [int][Math]::Floor($c[1])) | Out-Null
}
# Drag (still holding the third press) by $dx DIPs, and let go.
function drag([double]$dx) {
  $x = $script:px + [int]($dx * $s)
  post 0x0200 1 $x $script:py; Start-Sleep -Milliseconds 300
  post 0x0202 0 $x $script:py; Start-Sleep -Milliseconds 600
}
# Drag to a screen point in a few steps, and let go.
function drag_to($x, $y) {
  $w = win; $x0 = $w.l + $script:px; $y0 = $w.t + $script:py
  foreach ($k in 0.34, 0.67, 1.0) { post_at 0x0200 1 ($x0 + ($x - $x0) * $k) ($y0 + ($y - $y0) * $k); Start-Sleep -Milliseconds 250 }
  post_at 0x0202 0 $x $y; Start-Sleep -Milliseconds 800
}
try {
  $text = ($original -replace '(?m)^(open_on|notch_x|notch_edge|toast_style|together)=.*\r?\n', '') + "open_on=hover`ntoast_style=notch`ntogether=stacked`n"
  Set-Content $settings $text -NoNewline
  launch
  $w0 = win; $mid = [int](($w0.l + $w0.r) / 2); $s = ($w0.r - $w0.l) / 700
  "  window at $($w0.l)..$($w0.r), screen $monW x $monH px, work area $($work.Left),$($work.Top) $($work.Width) x $($work.Height), scale $s"
  check "it starts in the middle of the top ($mid vs $([int]($monW / 2)))" ([Math]::Abs($mid - $monW / 2) -le 1)

  "Short triple click:"
  triple 900
  post 0x0202 0 $script:px $script:py; Start-Sleep -Milliseconds 400
  check "let go before 2 s, the panel is still open ($(depth) px)" ((depth) -gt 100)
  away

  "Triple click and hold:"
  triple 1200
  check "after 1.2 s the panel is still open ($(depth) px)" ((depth) -gt 100)
  Start-Sleep -Milliseconds 1300
  shot 'm1-move-mode'
  check "after 2.5 s move mode closed it ($(depth) px)" ((depth) -lt 60)
  drag 200
  $w1 = win
  $moved = $w1.l - $w0.l
  check "dragged 200 DIPs right, the window moved $moved px ($([int](200 * $s)) expected)" ([Math]::Abs($moved - 200 * $s) -le 2)
  $x = [double](saved 'notch_x')
  check "notch_x saved as $x ($([Math]::Round(200 * $s / $monW, 4)) expected)" ([Math]::Abs($x - 200 * $s / $monW) -lt 0.002)
  away
  check "after letting go the notch is at rest, not open ($(depth) px)" ((depth) -lt 60)

  "Snap back to the middle:"
  triple 2500
  drag -195
  check "5 DIPs from the middle it snaps there (window at $((win).l), started at $($w0.l))" ((win).l -eq $w0.l)
  check "notch_x saved as $(saved 'notch_x')" ([double](saved 'notch_x') -eq 0)
  away

  "Far to the right of the top:"
  triple 2500
  drag_to ($monW - 300) 20
  $w3 = win; $c = $w3.l + 350 * $s; $room = $monW - $c
  "  notch centre at $c, $room px from the right edge"
  check "the open panel still fits ($room px >= half the panel)" ($room -ge 250 * $s)
  check "but it got near the side ($room px < 400 DIPs), still on the top ($(saved 'notch_edge'))" (($room -lt 400 * $s) -and ((saved 'notch_edge') -eq 'top'))
  away

  "To the left edge:"
  triple 2500
  drag_to 3 ([int]($monH * 0.45))
  $w = win
  shot 'm2-left-rest'
  check "notch_edge saved as $(saved 'notch_edge')" ((saved 'notch_edge') -eq 'left')
  check "the window stands on the left ($($w.l) vs $($work.Left), $($w.r - $w.l) x $($w.b - $w.t) px)" (($w.l -eq $work.Left) -and ($w.r - $w.l -eq [int](190 * $s)) -and ($w.b - $w.t -eq [int](700 * $s)))
  $cy = $w.t + 350 * $s
  check "centred near where it was dropped ($cy vs $([int]($monH * 0.45)), or as far as the panel lets it)" (([Math]::Abs($cy - $monH * 0.45) -le 4) -or ([Math]::Abs($cy - $monH / 2) -le 4))
  check "at rest it's a thin bar along the edge ($(depth) px deep)" ((depth) -lt 60)
  push 'left'; Start-Sleep -Milliseconds 1200
  shot 'm3-left-open'
  check "pushed against the edge on it, it opens sideways ($(depth) px deep)" ((depth) -gt 200)
  away
  check "and closes again ($(depth) px)" ((depth) -lt 60)

  "To the right edge:"
  triple 2500
  drag_to ($monW - 3) ([int]($monH / 2))
  $w = win
  shot 'm4-right-rest'
  check "notch_edge saved as $(saved 'notch_edge')" ((saved 'notch_edge') -eq 'right')
  check "the window stands on the right ($($w.r) vs $($work.Right))" (($w.r -eq $work.Right) -and ($w.r - $w.l -eq [int](190 * $s)))
  push 'right'; Start-Sleep -Milliseconds 1200
  shot 'm5-right-open'
  check "pushed against the edge on it, it opens ($(depth) px deep)" ((depth) -gt 200)
  away

  "To the bottom edge:"
  triple 2500
  drag_to ([int]($monW * 0.4)) ($work.Bottom - 3)
  $w = win
  shot 'm6-bottom-rest'
  check "notch_edge saved as $(saved 'notch_edge')" ((saved 'notch_edge') -eq 'bottom')
  check "the window sits on the work area's bottom ($($w.b) vs $($work.Bottom))" (($w.b -eq $work.Bottom) -and ($w.r - $w.l -eq [int](700 * $s)))
  push 'bottom'; Start-Sleep -Milliseconds 1200
  shot 'm7-bottom-open'
  check "it opens upwards ($(depth) px tall)" ((depth) -gt 200)
  away
  $wb = win

  "Restart:"
  launch
  $w = win
  check "it comes back on the bottom where it was left ($($w.l),$($w.t) vs $($wb.l),$($wb.t))" (($w.l -eq $wb.l) -and ($w.t -eq $wb.t))

  "Into the top-left corner:"
  $g = [int][Math]::Round(10 * $s)
  triple 2500
  drag_to ($work.Left + 40) ($work.Top + 40)
  $w = win; $r = rgn
  shot 'm8-top-left-rest'
  check "notch_edge saved as $(saved 'notch_edge')" ((saved 'notch_edge') -eq 'top_left')
  check "the window floats $g px in from the corner ($($w.l),$($w.t) vs $($work.Left + $g),$($work.Top + $g))" (($w.l -eq $work.Left + $g) -and ($w.t -eq $work.Top + $g) -and ($w.r - $w.l -eq [int](700 * $s)))
  check "the island hugs the window's left, rounded on top too (region $($r.l),$($r.t))" (($r.l -eq 0) -and ($r.t -eq 0))
  push 'top_left'; Start-Sleep -Milliseconds 1200
  $r = rgn
  shot 'm9-top-left-open'
  check "pushed against the screen's top beside it, it opens ($(depth) px)" ((depth) -gt 200)
  check "it grows out of the corner (region left $($r.l))" ($r.l -eq 0)
  away
  check "and closes again ($(depth) px)" ((depth) -lt 60)

  "Into the bottom-right corner:"
  triple 2500
  drag_to ($work.Right - 40) ($work.Bottom - 40)
  $w = win
  shot 'm10-bottom-right-rest'
  check "notch_edge saved as $(saved 'notch_edge')" ((saved 'notch_edge') -eq 'bottom_right')
  check "the window floats $g px in from the corner ($($w.r),$($w.b) vs $($work.Right - $g),$($work.Bottom - $g))" (($w.r -eq $work.Right - $g) -and ($w.b -eq $work.Bottom - $g))
  push 'bottom_right'; Start-Sleep -Milliseconds 1200
  $r = rgn
  shot 'm11-bottom-right-open'
  check "pushed against the screen's bottom beside it, it opens upwards ($(depth) px)" ((depth) -gt 200)
  check "it grows out of the corner (region right $($r.r) of $($w.r - $w.l))" ([Math]::Abs($r.r - ($w.r - $w.l)) -le 2)
  away
  $wc = win

  "Restart in a corner:"
  launch
  $w = win
  check "it comes back in the bottom-right corner ($($w.l),$($w.t) vs $($wc.l),$($wc.t))" (($w.l -eq $wc.l) -and ($w.t -eq $wc.t))

  "Back to the top:"
  triple 2500
  drag_to ([int]($monW / 2)) 3
  $w = win
  check "notch_edge saved as $(saved 'notch_edge'), notch_x $(saved 'notch_x')" (((saved 'notch_edge') -eq 'top') -and ([double](saved 'notch_x') -eq 0))
  check "the window is back where it started ($($w.l),$($w.t) vs $($w0.l),$($w0.t))" (($w.l -eq $w0.l) -and ($w.t -eq $w0.t) -and ($w.r -eq $w0.r))
} finally {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 300
  Set-Content $settings $original -NoNewline
  [M]::SetCursorPos($cur.x, $cur.y) | Out-Null
}
if ($script:fails) { "$($script:fails) check(s) failed" } else { 'all checks passed' }
