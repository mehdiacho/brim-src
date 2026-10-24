param([string]$Name = 'peek', [int]$X = -1, [int]$Y = 8, [switch]$Click, [int]$Wait = 900, [int]$W = 1100, [int]$H = 420)
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class P {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
}
'@
[P]::SetProcessDPIAware() | Out-Null
$sw = [P]::GetSystemMetrics(0)
if ($X -lt 0) { $X = [int]($sw / 2) }
[P]::SetCursorPos($X, $Y) | Out-Null
if ($Click) { Start-Sleep -Milliseconds 150; [P]::mouse_event(2,0,0,0,[IntPtr]::Zero); [P]::mouse_event(4,0,0,0,[IntPtr]::Zero) }
Start-Sleep -Milliseconds $Wait
$left = [int](($sw - $W) / 2)
$bmp = New-Object System.Drawing.Bitmap $W, $H
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($left, 0, 0, 0, $bmp.Size)
$bmp.Save("$PSScriptRoot\$Name.png")
"$Name left=$left"
