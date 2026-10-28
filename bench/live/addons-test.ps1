# The add-on host, with the crosshair add-on. Backs up settings.txt and starts Brim with no add-ons
# on, then switches the crosshair on from Brim (WM_ADDON_SWITCH to Brim's window, as the Add-ons
# page does): its process starts, the overlay shows at the screen's centre and the notch says
# "Crosshair on". Then: kill the add-on (Brim starts it again), switch it off (the process ends
# and the overlay goes), switch it on and kill Brim (the job object ends the add-on with it). That
# last step runs `-Kills` times, restarting Brim in between (the saved setting starts the add-on
# again), and times the add-on's end from Brim's: Brim itself can take a while to go after a kill,
# and only then does the job let go.
# Messages go to Brim's window only; the crosshair's window is only looked at. settings.txt is
# restored, and the add-on's folder is removed if this test made it.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [int]$Kills = 5)
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class A {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
}
'@
[A]::SetProcessDPIAware() | Out-Null
$scale = 1.5
$WM_ADDON_SWITCH = 0x8016   # WM_APP + 22: wParam the add-on's slot, lParam 0 off, 1 on
function brim { $h = [A]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function switch-crosshair($on) { [A]::PostMessageW((brim), $WM_ADDON_SWITCH, [IntPtr]0, [IntPtr]$on) | Out-Null }
function crosshair { Get-Process brim-crosshair -ErrorAction SilentlyContinue }
function overlay { $h = [A]::FindWindowW('BrimCrosshair', [NullString]::Value); if ($h -ne [IntPtr]::Zero -and [A]::IsWindowVisible($h)) { $h } }
function grab($l, $t, $w, $h, $name) {
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($l, $t, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $PSScriptRoot "addons-$name.png")); $b
}
function shot-notch($name) { $r = New-Object A+RECT; [A]::GetWindowRect((brim), [ref]$r) | Out-Null; (grab $r.L $r.T ([int](700 * $scale)) ([int](180 * $scale)) $name).Dispose() }
# The overlay's square and a margin round it; returns how many pixels are the default green.
function shot-overlay($name) {
  $h = overlay; if (-not $h) { Write-Host "  no overlay window showing"; return 0 }
  $r = New-Object A+RECT; [A]::GetWindowRect($h, [ref]$r) | Out-Null
  $b = grab ($r.L - 20) ($r.T - 20) ($r.R - $r.L + 40) ($r.B - $r.T + 40) $name
  $n = 0; for ($x = 0; $x -lt $b.Width; $x++) { for ($y = 0; $y -lt $b.Height; $y++) { $c = $b.GetPixel($x, $y); if ($c.G -gt 200 -and $c.R -lt 80 -and $c.B -lt 150) { $n++ } } }
  $b.Dispose(); Write-Host "  overlay at $($r.L),$($r.T) $($r.R - $r.L)x$($r.B - $r.T), $n green pixels"; $n
}
function wait-for($what, $secs, [scriptblock]$cond) {
  $t = [Diagnostics.Stopwatch]::StartNew()
  while ($t.Elapsed.TotalSeconds -lt $secs) { if (& $cond) { Write-Host "  $what after $([int]$t.Elapsed.TotalMilliseconds) ms"; return $true }; Start-Sleep -Milliseconds 100 }
  Write-Host "  FAIL: $what not within $secs s"; $false
}
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
$dir = "$data\addons\crosshair"; $made = -not (Test-Path $dir)
$fails = 0
function brim-window { [A]::FindWindowW('BrimWindow', [NullString]::Value) -ne [IntPtr]::Zero }
function start-brim {
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  if (-not (wait-for 'Brim started' 25 { brim-window })) { throw 'Brim did not start' }
}
Copy-Item $settings $backup -Force
try {
  $p = Get-Process brim, brim-crosshair -ErrorAction SilentlyContinue; $p | Stop-Process -Force; $p | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue
  ((Get-Content $settings) | Where-Object { $_ -notlike 'addons=*' }) + 'addons=' | Set-Content $settings
  start-brim
  Start-Sleep -Seconds 4
  if (crosshair) { "FAIL: the crosshair runs while off"; $fails++ } else { "off: no add-on process" }

  "switch on"
  switch-crosshair 1
  if (-not (wait-for 'process started' 5 { crosshair })) { $fails++ }
  Start-Sleep -Milliseconds 700; shot-notch '1-notice'
  if (-not (wait-for 'overlay showing' 5 { overlay })) { $fails++ }
  Start-Sleep -Milliseconds 300
  $green = shot-overlay '2-crosshair'
  if ($green -lt 20) { "FAIL: the crosshair isn't drawn"; $fails++ }
  Start-Sleep -Seconds 1; shot-notch '3-notice-later'
  $saved = (Get-Content $settings | Where-Object { $_ -like 'addons=*' }) -join ''
  "  settings: $saved"; if ($saved -ne 'addons=crosshair') { $fails++ }
  $p = crosshair; "  memory: $([math]::Round($p.PrivateMemorySize64 / 1MB, 1)) MB private, $([math]::Round($p.WorkingSet64 / 1MB, 1)) MB working set, CPU $($p.CPU) s"

  "kill the add-on"
  $old = $p.Id; $p | Stop-Process -Force
  if (-not (wait-for 'started again' 5 { (crosshair) -and (crosshair).Id -ne $old })) { $fails++ }
  if (-not (wait-for 'overlay back' 5 { overlay })) { $fails++ }

  "switch off"
  switch-crosshair 0
  if (-not (wait-for 'process ended' 4 { -not (crosshair) })) { $fails++ }
  if (overlay) { "FAIL: overlay still up"; $fails++ }
  $saved = (Get-Content $settings | Where-Object { $_ -like 'addons=*' }) -join ''
  "  settings: $saved"; if ($saved -ne 'addons=') { $fails++ }

  "switch on, then kill Brim"
  switch-crosshair 1
  if (-not (wait-for 'process started' 5 { crosshair })) { $fails++ }
  for ($k = 1; $k -le $Kills; $k++) {
    if ($k -gt 1) {
      start-brim
      if (-not (wait-for 'add-on started from the saved setting' 10 { crosshair })) { $fails++; continue }
    }
    Start-Sleep -Milliseconds 500
    # Brim's own process, not the banner watchdog, which is a brim.exe too.
    $id = [uint32]0; [A]::GetWindowThreadProcessId((brim), [ref]$id) | Out-Null
    $b = Get-Process -Id $id; $t = [Diagnostics.Stopwatch]::StartNew()
    $b | Stop-Process -Force; $b | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue
    $gone = $t.Elapsed.TotalSeconds
    if (Get-Process -Id $b.Id -ErrorAction SilentlyContinue) { "  FAIL: kill $k, Brim still there after 30 s"; $fails++; continue }
    # The job ends the add-on as Brim's last handle closes, so it should be all but at once.
    if (-not (wait-for "kill ${k}: Brim gone after $([int]($gone * 1000)) ms, add-on ended" 2 { -not (crosshair) })) { $fails++ }
  }
} finally {
  $p = Get-Process brim, brim-crosshair -ErrorAction SilentlyContinue; $p | Stop-Process -Force; $p | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue
  Copy-Item $backup $settings -Force; Remove-Item $backup
  if ($made) { Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue; if (-not (Get-ChildItem "$data\addons" -Force -ErrorAction SilentlyContinue)) { Remove-Item "$data\addons" -ErrorAction SilentlyContinue } }
}
"--- brim.log"
Get-Content "$data\brim.log" -Tail 80 | Select-String 'addon'
if ($fails) { "$fails FAILED" } else { 'all passed' }
