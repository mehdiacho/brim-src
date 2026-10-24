# Click the seek bar at 80%, film the bar, then click back where it was.
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class S {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
}
"@
[S]::SetProcessDPIAware() | Out-Null
$L = 1115; $R = 1600; $Y = 158
function grab { $b = New-Object Drawing.Bitmap 520, 40; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(1100, 140, 0, 0, $b.Size); $g.Dispose(); $b }
function click($x) { [S]::SetCursorPos($x, $Y) | Out-Null; Start-Sleep -Milliseconds 40; [S]::mouse_event(2,0,0,0,[IntPtr]::Zero); [S]::mouse_event(4,0,0,0,[IntPtr]::Zero) }
[S]::SetCursorPos(1280, 60) | Out-Null; Start-Sleep -Milliseconds 1200
$b0 = grab
$end = 0; for ($x = 15; $x -lt 505; $x++) { if ($b0.GetPixel($x, 18).R -gt 200) { $end = $x } }
$back = 1100 + $end
"bar end before: $back"
click ([int]($L + 0.8 * ($R - $L)))
$frames = @(); $sw = [Diagnostics.Stopwatch]::StartNew()
for ($i = 0; $i -lt 16; $i++) { $frames += ,@($sw.ElapsedMilliseconds, (grab)); while ($sw.ElapsedMilliseconds -lt ($i + 1) * 40) { } }
Start-Sleep -Milliseconds 300
click $back
$sheet = New-Object Drawing.Bitmap 520, (40 * 16); $g = [Drawing.Graphics]::FromImage($sheet)
$f = New-Object Drawing.Font 'Segoe UI', 9
for ($i = 0; $i -lt 16; $i++) { $g.DrawImage($frames[$i][1], 0, 40 * $i); $g.DrawString("$($frames[$i][0])", $f, [Drawing.Brushes]::Yellow, 2, 40 * $i) }
$sheet.Save("$PSScriptRoot\seek-glide.png"); "saved"
