# With a button under the notch: rest, pointer resting on the notch (see-through), pointer pushed
# to the edge (opens). Runs Brim with BRIM_LOG so the probe stats land in brim.log.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [string]$Look = "shape=pill`nears=0`n")
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Q {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
}
'@
[Q]::SetProcessDPIAware() | Out-Null
$settings = "$env:LOCALAPPDATA\Brim\settings.txt"
$original = Get-Content $settings -Raw
function shot($name) {
  $b = New-Object Drawing.Bitmap 900, 250; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen(830, 0, 0, 0, $b.Size); $b.Save("$PSScriptRoot\$name.png"); $g.Dispose()
}
try {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  Set-Content $settings (($original -replace '(?m)^(shape|ears|minimal)=.*\r?\n', '') + "minimal=0`n" + $Look) -NoNewline
  [Q]::SetCursorPos(400, 900) | Out-Null
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  Start-Sleep -Milliseconds 2500
  Start-Process powershell -ArgumentList '-NoProfile', '-WindowStyle', 'Hidden', '-File', "$PSScriptRoot\button-under.ps1", '-Seconds', '12'
  Start-Sleep -Milliseconds 2500
  shot 'see-rest'
  # Wander over the notch like someone heading for the button.
  for ($i = 0; $i -lt 20; $i++) { [Q]::SetCursorPos(1240 + $i * 4, 30 - $i); Start-Sleep -Milliseconds 40 }
  Start-Sleep -Milliseconds 500
  shot 'see-through'
  [Q]::SetCursorPos(1280, 0) | Out-Null; Start-Sleep -Milliseconds 900
  shot 'see-edge'
  [Q]::SetCursorPos(400, 900) | Out-Null; Start-Sleep -Milliseconds 6000
} finally {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 300
  Set-Content $settings $original -NoNewline
}
Get-Content "$env:LOCALAPPDATA\Brim\brim.log" -Tail 400 | Select-String 'probes' | Select-Object -Last 3
