# For each look ("shape:ears:roundness"): restart Brim with it, then capture rest, open panel
# (pushed against the top edge) and a volume OSD. Restores settings.txt afterwards.
param([string[]]$Looks = @('pill:0:round', 'pill:1:round', 'sun:0:round', 'sun:1:soft', 'pill:0:full'),
      [string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [string]$Extra = '')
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
  foreach ($l in $Looks) {
    $shape, $ears, $round = $l -split ':'
    Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 400
    $text = ($original -replace '(?m)^(shape|ears|roundness|hover_delay)=.*\r?\n', '') + "shape=$shape`nears=$ears`nroundness=$round`n$Extra"
    Set-Content $settings $text -NoNewline
    [S]::SetCursorPos(400, 900) | Out-Null
    Start-Process $Exe
    Start-Sleep -Milliseconds 3500
    $n = $l -replace ':', '-'
    shot "look-$n-rest"
    [S]::SetCursorPos(1280, 0) | Out-Null
    Start-Sleep -Milliseconds 1100
    shot "look-$n-open"
    [S]::SetCursorPos(400, 900) | Out-Null
    Start-Sleep -Milliseconds 900
    key 0xAF; Start-Sleep -Milliseconds 120; key 0xAE
    Start-Sleep -Milliseconds 600
    shot "look-$n-osd"
    Start-Sleep -Milliseconds 1800
  }
} finally {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Sleep -Milliseconds 300
  Set-Content $settings $original -NoNewline
}
