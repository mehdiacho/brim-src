# Capture frames as fast as possible while the pointer moves onto the notch (and later away).
param([string]$Name = "burst", [int]$Frames = 70, [int]$Skip = 0, [int]$Y = 0, [switch]$Leave)
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class B {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
}
'@
[B]::SetProcessDPIAware() | Out-Null
$dir = "$PSScriptRoot\$Name"; New-Item -ItemType Directory -Force $dir | Out-Null
Remove-Item "$dir\*.png" -ErrorAction SilentlyContinue
if ($Leave) { [B]::SetCursorPos(1280, 0) | Out-Null; Start-Sleep -Milliseconds 1500 } else { [B]::SetCursorPos(400, 900) | Out-Null; Start-Sleep -Milliseconds 1200 }
$bmps = @()
$sw = [Diagnostics.Stopwatch]::StartNew()
if ($Leave) { [B]::SetCursorPos(400, 900) | Out-Null } else { [B]::SetCursorPos(1280, $Y) | Out-Null }
for ($i = 0; $i -lt $Frames; $i++) {
  $b = New-Object Drawing.Bitmap 860, 260; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen(850, 0, 0, 0, $b.Size); $g.Dispose()
  $bmps += ,@($b, $sw.ElapsedMilliseconds)
}
$i = 0
foreach ($p in $bmps) { $p[0].Save(("{0}\{1:D2}-{2}ms.png" -f $dir, $i, $p[1])); $i++ }
[B]::SetCursorPos(400, 900) | Out-Null
"saved $i frames to $dir"
# Contact sheet: frames from the first that differs onward, half size, 3 columns.
$cols = 3; $tw = 430; $th = 130
$pick = $bmps | Select-Object -Skip $Skip -First 18
$rows = [math]::Ceiling($pick.Count / $cols)
$sheet = New-Object Drawing.Bitmap ($tw * $cols), ($th * $rows)
$g = [Drawing.Graphics]::FromImage($sheet); $g.Clear([Drawing.Color]::Magenta)
$k = 0
foreach ($p in $pick) {
  $x = ($k % $cols) * $tw; $y = [math]::Floor($k / $cols) * $th
  $g.DrawImage($p[0], $x, $y, $tw - 2, $th - 2)
  $g.DrawString("$($p[1])ms", (New-Object Drawing.Font 'Segoe UI', 9), [Drawing.Brushes]::Yellow, $x + 2, $y + $th - 18)
  $k++
}
$g.Dispose(); $sheet.Save("$PSScriptRoot\$Name-sheet.png")
