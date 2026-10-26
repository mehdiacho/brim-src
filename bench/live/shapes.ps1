# For each shape: restart Brim with it, then capture rest, open panel and a volume OSD.
param([string[]]$Shapes = @('pill', 'nusa', 'sun'), [string]$Exe = 'X:\Projects\brim\target\release\brim.exe')
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class S {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint f, UIntPtr e);
}
'@
[S]::SetProcessDPIAware() | Out-Null
$settings = "$env:LOCALAPPDATA\Brim\settings.txt"
$original = Get-Content $settings -Raw
function shot($name) {
  $b = New-Object Drawing.Bitmap 900, 250; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen(830, 0, 0, 0, $b.Size); $b.Save("$PSScriptRoot\$name.png"); $g.Dispose()
}
function key($vk) { [S]::keybd_event($vk, 0, 0, [UIntPtr]::Zero); [S]::keybd_event($vk, 0, 2, [UIntPtr]::Zero) }
try {
  foreach ($s in $Shapes) {
    Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 400
    $text = ($original -replace '(?m)^shape=.*\r?\n', '') + "shape=$s`n"
    Set-Content $settings $text -NoNewline
    [S]::SetCursorPos(400, 900) | Out-Null
    Start-Process $Exe
    Start-Sleep -Milliseconds 3500
    shot "shape-$s-rest"
    [S]::SetCursorPos(1280, 8) | Out-Null
    Start-Sleep -Milliseconds 1100
    shot "shape-$s-open"
    [S]::SetCursorPos(400, 900) | Out-Null
    Start-Sleep -Milliseconds 900
    key 0xAF; Start-Sleep -Milliseconds 120; key 0xAE
    Start-Sleep -Milliseconds 600
    shot "shape-$s-osd"
    Start-Sleep -Milliseconds 1800
  }
} finally {
  Set-Content $settings $original -NoNewline
}
