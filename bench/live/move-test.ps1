# Moving the notch along the edges (roadmap section 5).
# - Triple-click an empty spot of the open panel and hold: after about 2 s move mode starts and the
#   panel closes. Before that it hasn't.
# - Dragging along the top moves the window by the same amount and saves notch_x; letting go ends
#   it. Near the middle it snaps there. Dragged far to the side it goes right into the corner, and
#   opening there it grows away from the corner.
# - Dragged into a corner it wraps round it (squared up against both sides) and carries on down the
#   next edge from the corner, following the pointer.
# - Dragging to the left, right and bottom edges moves the notch there, its flat side on the edge.
#   What it shows stays upright: on a side it stands out like a tab, and opens the same way.
# - With "Islands in corners" on, a corner makes an island instead: a little way in from both
#   sides, opening out of its corner when the pointer is pushed against the screen's edge beside it.
# - A restart puts the notch back where it was left. Dragging back to the top puts it back.
# - A short triple click (let go before 2 s) doesn't start it.
# Runs with the pill shape and the default bar height, whatever is set; restores settings.txt after.
# The cursor is only moved; clicks and drags are posted only to BrimWindow.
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
# The notch's body in window pixels: its region, less what reaches past the window (the top
# corners tucked above it on an edge).
function body {
  $w = win; $r = rgn; $ww = $w.r - $w.l; $wh = $w.b - $w.t
  @{ l = [Math]::Max(0, $r.l); t = [Math]::Max(0, $r.t); r = [Math]::Min($ww, $r.r); b = [Math]::Min($wh, $r.b) }
}
# How tall the notch stands on the screen, pixels: what it shows is upright on every edge.
function tall { $b = body; $b.b - $b.t }
# How far it reaches into the screen from its edge, pixels.
function depth { $b = body; $w = win; switch -wildcard (saved 'notch_edge') { 'left' { $b.r } 'right' { ($w.r - $w.l) - $b.l } default { $b.r - $b.l } } }
$s = 1.5
# A window-relative point, given in pixels, posted to Brim.
function post($msg, $wp, $x, $y) {
  $l = [IntPtr](((([int]$y) -band 0xFFFF) -shl 16) -bor (([int]$x) -band 0xFFFF))
  [M]::PostMessageW((brim), $msg, [IntPtr]$wp, $l) | Out-Null
}
# The same, at a screen point.
function post_at($msg, $wp, $x, $y) { $w = win; post $msg $wp ($x - $w.l) ($y - $w.t) }
# Waits for a killed Brim to be really gone, which can take seconds, so the next start isn't turned
# away by it.
function stop-brim { $p = Get-Process brim -ErrorAction SilentlyContinue; $p | Stop-Process -Force; $p | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue }
function launch {
  stop-brim
  $script:proc = Start-Process $Exe -PassThru
  for ($i = 0; $i -lt 100 -and [M]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  if ($script:proc.HasExited) { throw "Brim exited at once (code $($script:proc.ExitCode))" }
  Start-Sleep -Milliseconds 2500
}
function away { [M]::SetCursorPos([int]($monW / 2), [int]($monH / 2)) | Out-Null; Start-Sleep -Milliseconds 1200 }
# Open the panel (the pointer pushed against the notch's edge), then triple-click an empty spot
# near the bottom left of it and hold for $hold ms. The panel is laid out as on the top edge,
# wherever it is, so the spot is found from its body.
function triple($hold) {
  $edge = saved 'notch_edge'; if (-not $edge) { $edge = 'top' }
  push $edge; Start-Sleep -Milliseconds 900
  $b = body; $wd = ($b.r - $b.l) / $s
  $script:px = [int]($b.l + (120 - (700 - $wd) / 2) * $s); $script:py = [int]($b.t + 158 * $s)
  post 0x0201 1 $px $py; post 0x0202 0 $px $py; Start-Sleep -Milliseconds 120
  post 0x0201 1 $px $py; post 0x0202 0 $px $py; Start-Sleep -Milliseconds 120
  post 0x0201 1 $px $py; Start-Sleep -Milliseconds $hold
}
# The pointer on the notch's middle, against its edge (the window's last pixel that way). An
# island's push is the same, at the screen's edge beside it.
function push($edge) {
  $w = win; $b = body; $mx = $w.l + [int](($b.l + $b.r) / 2); $my = $w.t + [int](($b.t + $b.b) / 2)
  $p = switch -wildcard ($edge) { 'left' { @($w.l, $my) } 'right' { @(($w.r - 1), $my) } 'bottom*' { @($mx, ($w.b - 1)) } default { @($mx, $w.t) } }
  [M]::SetCursorPos($p[0], $p[1]) | Out-Null
}
# Drag (still holding the third press) by $dx DIPs, and let go.
function drag([double]$dx) {
  $x = $script:px + [int]($dx * $s)
  post 0x0200 1 $x $script:py; Start-Sleep -Milliseconds 300
  post 0x0202 0 $x $script:py; Start-Sleep -Milliseconds 600
}
# Drag through screen points in turn without letting go.
function drag_through($points) { foreach ($p in $points) { post_at 0x0200 1 $p[0] $p[1]; Start-Sleep -Milliseconds 250 } }
# Drag to a screen point in a few steps, and let go.
function drag_to($x, $y) {
  $w = win; $x0 = $w.l + $script:px; $y0 = $w.t + $script:py
  drag_through @(0.34, 0.67, 1.0 | ForEach-Object { , @(($x0 + ($x - $x0) * $_), ($y0 + ($y - $y0) * $_)) })
  post_at 0x0202 0 $x $y; Start-Sleep -Milliseconds 800
}
# Restart Brim with a setting changed.
function relaunch_with($key, $value) {
  stop-brim
  $t = (Get-Content $settings -Raw) -replace "(?m)^$key=.*\r?\n", ''
  Set-Content $settings ($t + "$key=$value`n") -NoNewline
  launch
}
try {
  # The heights below are the pill's, under 60 px at rest even with music playing; the sun and a
  # taller bar stand higher, so they're set back to the defaults for the test.
  $text = ($original -replace '(?m)^(open_on|notch_x|notch_edge|toast_style|together|corner_island|shape|bar_height)=.*\r?\n', '') + "open_on=hover`ntoast_style=notch`ntogether=stacked`nshape=pill`nbar_height=0`n"
  Set-Content $settings $text -NoNewline
  launch
  $w0 = win; $mid = [int](($w0.l + $w0.r) / 2); $s = ($w0.r - $w0.l) / 700
  "  window at $($w0.l)..$($w0.r), screen $monW x $monH px, work area $($work.Left),$($work.Top) $($work.Width) x $($work.Height), scale $s"
  check "it starts in the middle of the top ($mid vs $([int]($monW / 2)))" ([Math]::Abs($mid - $monW / 2) -le 1)

  "Short triple click:"
  triple 900
  post 0x0202 0 $script:px $script:py; Start-Sleep -Milliseconds 400
  check "let go before 2 s, the panel is still open ($(tall) px)" ((tall) -gt 100)
  away

  "Triple click and hold:"
  triple 1200
  check "after 1.2 s the panel is still open ($(tall) px)" ((tall) -gt 100)
  Start-Sleep -Milliseconds 1300
  shot 'm1-move-mode'
  check "after 2.5 s move mode closed it ($(tall) px)" ((tall) -lt 60)
  drag 200
  $w1 = win
  $moved = $w1.l - $w0.l
  check "dragged 200 DIPs right, the window moved $moved px ($([int](200 * $s)) expected)" ([Math]::Abs($moved - 200 * $s) -le 2)
  $x = [double](saved 'notch_x')
  check "notch_x saved as $x ($([Math]::Round(200 * $s / $monW, 4)) expected)" ([Math]::Abs($x - 200 * $s / $monW) -lt 0.002)
  away
  check "after letting go the notch is at rest, not open ($(tall) px)" ((tall) -lt 60)

  "Snap back to the middle:"
  triple 2500
  drag -195
  check "5 DIPs from the middle it snaps there (window at $((win).l), started at $($w0.l))" ((win).l -eq $w0.l)
  check "notch_x saved as $(saved 'notch_x')" ([double](saved 'notch_x') -eq 0)
  away

  # Along the top to the right, where the grab (the panel's left part) carries the notch past the
  # pointer. Opening it there isn't checked: it's over a maximised window's buttons, where the
  # notch steps aside.
  "All the way along the top:"
  triple 2500
  drag_to ($monW - 300) 20
  $w = win; $b = body
  shot 'm2-top-corner'
  check "still on the top ($(saved 'notch_edge')), notch_x $(saved 'notch_x')" (((saved 'notch_edge') -eq 'top') -and ([double](saved 'notch_x') -eq 0.5))
  check "the window is against the screen's right ($($w.r) vs $monW)" ($w.r -eq $monW)
  check "the notch went right into the corner (body right $($w.l + $b.r) vs $monW)" ([Math]::Abs($w.l + $b.r - $monW) -le 2)
  # Back to the middle for the next step, which opens it first.
  relaunch_with 'notch_x' 0

  "Round the top-left corner:"
  triple 2500
  drag_through @(, @(($work.Left + 20), 20))
  Start-Sleep -Milliseconds 700
  shot 'm3-wrapped'
  $b = body; $w = win
  check "in the corner it squares up against both sides ($($w.l + $b.l),$($w.t + $b.t) vs $($work.Left),0)" (([Math]::Abs($w.l + $b.l - $work.Left) -le 2) -and ($w.t + $b.t -eq 0))
  # Leaving the corner 200 px down, it starts tucked into the corner, then follows the pointer.
  $down = 450
  drag_through @(@(($work.Left + 3), 200), @(($work.Left + 3), $down))
  post_at 0x0202 0 ($work.Left + 3) $down; Start-Sleep -Milliseconds 900
  $w = win; $b = body
  shot 'm4-left-rest'
  check "it carries on down the left edge (notch_edge $(saved 'notch_edge'))" ((saved 'notch_edge') -eq 'left')
  check "the window stands on the left ($($w.l) vs $($work.Left), $($w.r - $w.l) x $($w.b - $w.t) px)" (($w.l -eq $work.Left) -and ($w.r - $w.l -eq [int](700 * $s)) -and ($w.b - $w.t -eq [int](190 * $s)))
  # Its length along the side counts the ears, so it's measured by its middle.
  $cy = $w.t + ($b.t + $b.b) / 2; $want = $down - 200 + 13 * $s
  check "it followed the pointer down from the corner (middle at $cy, $want expected)" ([Math]::Abs($cy - $want) -le 6)
  check "at rest it's an upright tab ($(tall) px long with its ears, $(depth) px out)" (((tall) -lt 80) -and ((depth) -gt 100))
  push 'left'; Start-Sleep -Milliseconds 1200
  shot 'm5-left-open'
  check "pushed against the edge on it, it opens upright ($(tall) px tall, $(depth) px out)" (((tall) -gt 200) -and ((depth) -gt 400 * $s))
  away
  check "and closes again ($(tall) px)" ((tall) -lt 80)

  "To the right edge:"
  triple 2500
  drag_to ($monW - 3) ([int]($monH * 0.45))
  $w = win; $b = body
  shot 'm6-right-rest'
  check "notch_edge saved as $(saved 'notch_edge')" ((saved 'notch_edge') -eq 'right')
  check "the window stands on the right ($($w.r) vs $($work.Right))" ($w.r -eq $work.Right)
  $cy = $w.t + ($b.t + $b.b) / 2
  check "centred where it was dropped ($cy vs $([int]($monH * 0.45)))" ([Math]::Abs($cy - $monH * 0.45) -le 4)
  push 'right'; Start-Sleep -Milliseconds 1200
  shot 'm7-right-open'
  check "pushed against the edge on it, it opens upright ($(tall) px tall, $(depth) px out)" (((tall) -gt 200) -and ((depth) -gt 400 * $s))
  away

  "To the bottom edge:"
  triple 2500
  drag_to ([int]($monW * 0.4)) ($work.Bottom - 3)
  $w = win
  shot 'm8-bottom-rest'
  check "notch_edge saved as $(saved 'notch_edge')" ((saved 'notch_edge') -eq 'bottom')
  check "the window sits on the work area's bottom ($($w.b) vs $($work.Bottom))" (($w.b -eq $work.Bottom) -and ($w.r - $w.l -eq [int](700 * $s)))
  push 'bottom'; Start-Sleep -Milliseconds 1200
  shot 'm9-bottom-open'
  check "it opens upwards ($(tall) px tall)" ((tall) -gt 200)
  away
  $wb = win

  "Restart with islands in corners:"
  relaunch_with 'corner_island' 1
  $w = win
  check "it comes back on the bottom where it was left ($($w.l),$($w.t) vs $($wb.l),$($wb.t))" (($w.l -eq $wb.l) -and ($w.t -eq $wb.t))

  "Into the top-left corner:"
  $g = [int][Math]::Round(10 * $s)
  triple 2500
  drag_to ($work.Left + 40) ($work.Top + 40)
  Start-Sleep -Milliseconds 400
  $w = win; $b = body
  shot 'm10-top-left-rest'
  check "notch_edge saved as $(saved 'notch_edge')" ((saved 'notch_edge') -eq 'top_left')
  check "the island floats $g px in from both sides ($($w.l + $b.l),$($w.t + $b.t) vs $($work.Left + $g),$($work.Top + $g))" (([Math]::Abs($w.l + $b.l - $work.Left - $g) -le 1) -and ([Math]::Abs($w.t + $b.t - $work.Top - $g) -le 1))
  push 'top_left'; Start-Sleep -Milliseconds 1200
  $b = body
  shot 'm11-top-left-open'
  check "pushed against the screen's top beside it, it opens ($(tall) px)" ((tall) -gt 200)
  check "it grows out of the corner (left at $($w.l + $b.l))" ([Math]::Abs($w.l + $b.l - $work.Left - $g) -le 1)
  away
  check "and closes again ($(tall) px)" ((tall) -lt 60)

  "Into the bottom-right corner:"
  triple 2500
  drag_to ($work.Right - 40) ($work.Bottom - 40)
  Start-Sleep -Milliseconds 400
  $w = win; $b = body
  shot 'm12-bottom-right-rest'
  check "notch_edge saved as $(saved 'notch_edge')" ((saved 'notch_edge') -eq 'bottom_right')
  check "the island floats $g px in from both sides ($($w.l + $b.r),$($w.t + $b.b) vs $($work.Right - $g),$($work.Bottom - $g))" (([Math]::Abs($w.l + $b.r - $work.Right + $g) -le 2) -and ([Math]::Abs($w.t + $b.b - $work.Bottom + $g) -le 2))
  push 'bottom_right'; Start-Sleep -Milliseconds 1200
  $b = body
  shot 'm13-bottom-right-open'
  check "pushed against the screen's bottom beside it, it opens upwards ($(tall) px)" ((tall) -gt 200)
  check "it grows out of the corner (right at $($w.l + $b.r))" ([Math]::Abs($w.l + $b.r - $work.Right + $g) -le 2)
  away
  $wc = win; $bc = body

  "Restart in a corner:"
  launch
  $w = win; $b = body
  check "it comes back in the bottom-right corner ($($w.l + $b.r),$($w.t + $b.b) vs $($wc.l + $bc.r),$($wc.t + $bc.b))" (($w.l + $b.r -eq $wc.l + $bc.r) -and ($w.t + $b.b -eq $wc.t + $bc.b))

  "Back to the top:"
  triple 2500
  drag_to ([int]($monW / 2)) 3
  $w = win
  check "notch_edge saved as $(saved 'notch_edge'), notch_x $(saved 'notch_x')" (((saved 'notch_edge') -eq 'top') -and ([double](saved 'notch_x') -eq 0))
  check "the window is back where it started ($($w.l),$($w.t) vs $($w0.l),$($w0.t))" (($w.l -eq $w0.l) -and ($w.t -eq $w0.t) -and ($w.r -eq $w0.r))
} finally {
  stop-brim
  Set-Content $settings $original -NoNewline
  [M]::SetCursorPos($cur.x, $cur.y) | Out-Null
}
if ($script:fails) { "$($script:fails) check(s) failed" } else { 'all checks passed' }
