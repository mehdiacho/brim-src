# Keeping out of the way (roadmap section 6), with our own fake title bar under the notch
# (caption-under.ps1: caption everywhere, a red HTCLOSE square under the notch's left part).
# - Step aside: the pointer just below the notch, then on the "close button", then pushed to the
#   edge there. The notch must be a thin line and the point must belong to the test window.
# - The hover area: points just beside the notch's sides mustn't open it or belong to Brim.
# - Open on click: on the caption the notch lights up and takes clicks without opening; a click
#   (posted to BrimWindow) opens it. Off the notch a posted click does nothing.
# Only the cursor is moved; clicks go only to BrimWindow. Restores settings.txt.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe')
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class A {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out P p);
  [StructLayout(LayoutKind.Sequential)] public struct P { public int x, y; }
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int l, t, r, b; }
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(P p);
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern int GetWindowRgnBox(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint f);
}
'@
[A]::SetProcessDPIAware() | Out-Null
$settings = "$env:LOCALAPPDATA\Brim\settings.txt"
$original = Get-Content $settings -Raw
$cur = New-Object A+P; [A]::GetCursorPos([ref]$cur) | Out-Null
$out = "$PSScriptRoot\aside"; New-Item -ItemType Directory $out -Force | Out-Null
$script:fails = 0
function shot($name) {
  $b = New-Object Drawing.Bitmap 1000, 160; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen(780, 0, 0, 0, $b.Size); $b.Save("$out\$name.png"); $g.Dispose()
}
function brim { $h = [A]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function owner($x, $y) {
  $p = New-Object A+P; $p.x = $x; $p.y = $y
  $sb = New-Object Text.StringBuilder 64
  [A]::GetClassName([A]::GetAncestor([A]::WindowFromPoint($p), 2), $sb, 64) | Out-Null
  "$sb"
}
# The notch's outline in screen pixels: Brim's window region, which is the outline.
function notch {
  $w = New-Object A+RECT; $r = New-Object A+RECT
  [A]::GetWindowRect((brim), [ref]$w) | Out-Null; [A]::GetWindowRgnBox((brim), [ref]$r) | Out-Null
  [pscustomobject]@{ l = $w.l + $r.l; r = $w.l + $r.r; h = [Math]::Max(0, $r.b) }
}
function check($what, $ok) { if ($ok) { "  ok   $what" } else { "  FAIL $what"; $script:fails++ } }
function to($x, $y, $ms = 500) { [A]::SetCursorPos($x, $y) | Out-Null; Start-Sleep -Milliseconds $ms }
function click($x, $y) {
  $w = New-Object A+RECT; [A]::GetWindowRect((brim), [ref]$w) | Out-Null
  $l = [IntPtr](((($y - $w.t) -band 0xFFFF) -shl 16) -bor (($x - $w.l) -band 0xFFFF))
  [A]::PostMessageW((brim), 0x0201, [IntPtr]1, $l) | Out-Null   # WM_LBUTTONDOWN
  [A]::PostMessageW((brim), 0x0202, [IntPtr]0, $l) | Out-Null   # WM_LBUTTONUP
  Start-Sleep -Milliseconds 700
}
function launch($extra) {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  $text = ($original -replace '(?m)^(shape|ears|minimal|mascot|open_on|peek)=.*\r?\n', '') + "shape=pill`nears=0`nminimal=0`nmascot=0`n" + $extra
  Set-Content $settings $text -NoNewline
  to 1280 700 0
  $env:BRIM_LOG = '1'; $script:proc = Start-Process $Exe -PassThru; Remove-Item Env:BRIM_LOG
  for ($i = 0; $i -lt 40 -and [A]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  if ($script:proc.HasExited) { throw "Brim exited at once (code $($script:proc.ExitCode))" }
  Start-Sleep -Milliseconds 2500
  # The test bar is topmost too; Brim goes back above it.
  [A]::SetWindowPos((brim), [IntPtr](-1), 0, 0, 0, 0, 0x13) | Out-Null
}
try {
  Start-Process powershell -ArgumentList '-NoProfile', '-WindowStyle', 'Hidden', '-File', "$PSScriptRoot\caption-under.ps1", '-Seconds', '60'
  # Wait for its window (1.5 s at least; a slow PC such as the NAS test VM takes longer).
  Start-Sleep -Milliseconds 1500
  for ($i = 0; $i -lt 120 -and (owner 1600 20) -notlike 'WindowsForms*'; $i++) { Start-Sleep -Milliseconds 250 }

  "Hover (default):"
  launch "open_on=hover`n"
  $n = notch; "  notch at rest: x $($n.l)..$($n.r), $($n.h) px tall"
  shot 'a1-rest'
  $bx = 1195
  to $bx ($n.h + 12)
  $thin = (notch).h
  shot 'a2-near-button'
  check "just below the button, the notch steps aside (height $thin px)" ($thin -le 8)
  to $bx 20
  shot 'a3-on-button'
  check "on the button, the notch stays a line ($((notch).h) px)" ((notch).h -le 8)
  check "the button's point belongs to the test window ($(owner $bx 20))" ((owner $bx 20) -like 'WindowsForms*')
  to $bx 0
  shot 'a4-button-edge'
  check "pushed to the edge on the button, it doesn't open ($((notch).h) px)" ((notch).h -le 8)
  to 1280 700 900
  check "away again, it springs back ($((notch).h) px)" ((notch).h -ge ($n.h - 2))
  shot 'a5-back'

  # The hover area: 3 px beside each side, over the caption (which would open it if it counted).
  $n = notch
  foreach ($x in @(($n.l - 3), ($n.r + 3))) {
    to 1280 700 400; to $x 12 600
    check "3 px beside the notch at x $x it stays shut ($((notch).h) px) and isn't Brim ($(owner $x 12))" (((notch).h -le ($n.h + 2)) -and ((owner $x 12) -ne 'BrimWindow'))
  }
  to 1280 700 400; to 1300 12 700
  $open = (notch).h
  shot 'a6-caption-opens'
  check "on the caption it opens ($open px)" ($open -gt 100)
  to 1280 700 1200

  "Open on click:"
  launch "open_on=click`n"
  $n = notch
  to 1300 12 700
  shot 'b1-lit'
  check "on the caption it lights up but stays shut ($((notch).h) px)" ((notch).h -le ($n.h + 2))
  check "and takes clicks there ($(owner 1300 12))" ((owner 1300 12) -eq 'BrimWindow')
  to $bx 20 600
  check "on the button it steps aside instead ($((notch).h) px), the click goes to the window ($(owner $bx 20))" (((notch).h -le 8) -and ((owner $bx 20) -ne 'BrimWindow'))
  to 1280 700 600
  click 1300 12
  check "a click with the pointer away doesn't open it ($((notch).h) px)" ((notch).h -le ($n.h + 2))
  to 1300 12 700
  click 1300 12
  shot 'b2-clicked'
  check "a click on the lit notch opens it ($((notch).h) px)" ((notch).h -gt 100)
  to 1280 700 1200
  check "it closes as usual when the pointer leaves ($((notch).h) px)" ((notch).h -le ($n.h + 2))
} finally {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 300
  Set-Content $settings $original -NoNewline
  [A]::SetCursorPos($cur.x, $cur.y) | Out-Null
  Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" | Where-Object { $_.CommandLine -like '*caption-under.ps1*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
}
Get-Content "$env:LOCALAPPDATA\Brim\brim.log" -Tail 400 | Select-String 'probes' | Select-Object -Last 2
if ($script:fails) { "$($script:fails) check(s) failed" } else { 'all checks passed' }
