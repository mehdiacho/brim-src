# Hover rule and minimal mode: rest, pointer resting just under the top edge, pointer pushed to the
# edge; then minimal mode with the mascot on. Restores settings.txt.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe')
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class R {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [StructLayout(LayoutKind.Sequential)] public struct P { public int x, y; }
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(P p);
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
}
'@
[R]::SetProcessDPIAware() | Out-Null
$settings = "$env:LOCALAPPDATA\Brim\settings.txt"
$original = Get-Content $settings -Raw
function shot($name) {
  $b = New-Object Drawing.Bitmap 900, 250; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen(830, 0, 0, 0, $b.Size); $b.Save("$PSScriptRoot\$name.png"); $g.Dispose()
}
function launch($extra) {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  $text = ($original -replace '(?m)^(shape|ears|roundness|hover_delay|minimal|mascot)=.*\r?\n', '') + $extra
  Set-Content $settings $text -NoNewline
  [R]::SetCursorPos(400, 900) | Out-Null
  Start-Process $Exe; Start-Sleep -Milliseconds 3500
}
try {
  $p = New-Object R+P; $p.x = 1280; $p.y = 12
  $sb = New-Object Text.StringBuilder 64
  [R]::GetClassName([R]::GetAncestor([R]::WindowFromPoint($p), 2), $sb, 64) | Out-Null
  "under (1280,12): $sb"
  launch "shape=pill`nminimal=0`nmascot=1`n"
  [R]::SetCursorPos(1280, 12) | Out-Null; Start-Sleep -Milliseconds 700; shot 'reach-rest-12'
  [R]::SetCursorPos(1280, 0) | Out-Null; Start-Sleep -Milliseconds 700; shot 'reach-edge'
  [R]::SetCursorPos(400, 900) | Out-Null; Start-Sleep -Milliseconds 1500
  launch "shape=pill`nminimal=1`nmascot=1`n"
  shot 'minimal-pill'
  launch "shape=sun`nminimal=1`nmascot=1`n"
  shot 'minimal-sun'
  launch "shape=sun`nminimal=0`nmascot=1`n"
  shot 'mascot-sun'
} finally {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 300
  Set-Content $settings $original -NoNewline
}

if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
