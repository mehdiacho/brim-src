# Signed add-on downloads (#35), from local catalogues made by store-fixtures.ps1.
#
#   bench\live\run.ps1 store-test.ps1 '-Exe <brim.exe> [-Fixtures dir]'
#
# Brim runs from a copy of -Exe in a folder of its own, so no add-on build sits next to it and
# everything has to come from the catalogue (BRIM_ADDONS_FEED). Messages go to Brim's window only
# (WM_ADDON_SWITCH, as the Add-ons page's buttons do). Steps:
#   1. good catalogue: add the crosshair, check it landed signed, switch it on (it runs from the
#      add-ons folder), off, remove it (the folder goes);
#   2. add it again, then overwrite the installed exe with an unsigned build: switching on must
#      refuse, and no add-on process may start;
#   3. the tampered, bad-hash and unsigned catalogues: add must refuse, and leave no exe behind.
# settings.txt, an existing addons\crosshair folder and addons\versions.txt are put back after.
param(
    [string] $Exe = 'X:\Projects\brim\target\release\brim.exe',
    [string] $Fixtures = 'X:\Projects\brim-tests\fixtures\store'
)
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class S {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
}
'@
[S]::SetProcessDPIAware() | Out-Null
$scale = 1.5
$WM_ADDON_SWITCH = 0x8016   # WM_APP + 22: wParam the slot; lParam 0 off, 1 on, 3 add, 4 remove, 5 read the catalogue
$CROSSHAIR = 0
function brim { $h = [S]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function post($how) { [S]::PostMessageW((brim), $WM_ADDON_SWITCH, [IntPtr]$CROSSHAIR, [IntPtr]$how) | Out-Null }
function crosshair { Get-Process brim-crosshair -ErrorAction SilentlyContinue }
$shots = Join-Path $PSScriptRoot 'store'; New-Item -ItemType Directory -Force $shots | Out-Null
function shot-notch($name) {
  $r = New-Object S+RECT; [S]::GetWindowRect((brim), [ref]$r) | Out-Null
  $w = [int](700 * $scale); $h = [int](180 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $shots "$name.png")); $b.Dispose()
}
function wait-for($what, $secs, [scriptblock]$cond) {
  $t = [Diagnostics.Stopwatch]::StartNew()
  while ($t.Elapsed.TotalSeconds -lt $secs) { if (& $cond) { Write-Host "  $what after $([int]$t.Elapsed.TotalMilliseconds) ms"; return $true }; Start-Sleep -Milliseconds 100 }
  Write-Host "  FAIL: $what not within $secs s"; $false
}
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
$log = "$data\brim.log"
$dir = "$data\addons\crosshair"; $exeIn = "$dir\brim-crosshair.exe"; $record = "$dir\installed.json"
$floor = "$data\addons\versions.txt"
$aside = "$data\addons\crosshair.store-test-bak"; $floorAside = "$floor.store-test-bak"
$run = Join-Path $env:TEMP 'brim-store-test'
$fails = 0
function fail($why) { Write-Host "  FAIL: $why"; $script:fails++ }
function new-log-lines { if (Test-Path $log) { Get-Content $log | Select-Object -Skip $script:logAt } }

function start-brim($catalogue) {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  $script:logAt = if (Test-Path $log) { (Get-Content $log).Count } else { 0 }
  $env:BRIM_LOG = '1'; $env:BRIM_ADDONS_FEED = 'file:///' + ("$Fixtures\$catalogue\addons.json" -replace '\\', '/' -replace ' ', '%20')
  Start-Process "$run\brim.exe"
  Remove-Item Env:BRIM_LOG, Env:BRIM_ADDONS_FEED
  if (-not (wait-for 'Brim window' 10 { [S]::FindWindowW('BrimWindow', [NullString]::Value) -ne [IntPtr]::Zero })) { throw 'Brim did not start' }
  Start-Sleep -Seconds 2
  post 5; Start-Sleep -Seconds 1
}

Copy-Item $settings $backup -Force
if (Test-Path $dir) { Move-Item $dir $aside -Force }
if (Test-Path $floor) { Move-Item $floor $floorAside -Force }
try {
  Remove-Item $run -Recurse -Force -ErrorAction SilentlyContinue
  New-Item -ItemType Directory $run | Out-Null
  Copy-Item $Exe "$run\brim.exe"
  ((Get-Content $settings) | Where-Object { $_ -notlike 'addons=*' }) + 'addons=' | Set-Content $settings

  "1. install from the good catalogue"
  start-brim 'good'
  post 3
  if (wait-for 'installed' 15 { Test-Path $record }) {
    $sig = Get-AuthenticodeSignature $exeIn
    "  signature: $($sig.Status), $($sig.SignerCertificate.Subject), $($sig.SignerCertificate.Thumbprint)"
    if ($sig.SignerCertificate.Thumbprint -ne (New-Object Security.Cryptography.X509Certificates.X509Certificate2 "$PSScriptRoot\..\..\packaging\Brim.cer").Thumbprint) { fail 'not signed by Brim' }
  } else { $fails++ }
  Start-Sleep -Milliseconds 600; shot-notch '1-added'
  post 1
  if (wait-for 'running' 6 { crosshair }) {
    $p = (crosshair).Path; "  runs from $p"
    if ($p -ne $exeIn) { fail "runs from the wrong place" }
  } else { $fails++ }
  post 0
  if (-not (wait-for 'stopped' 5 { -not (crosshair) })) { $fails++ }
  post 4
  if (-not (wait-for 'folder removed' 8 { -not (Test-Path $dir) })) { $fails++ }

  "2. a swapped exe doesn't start"
  post 3
  if (-not (wait-for 'installed again' 15 { Test-Path $record })) { $fails++ }
  Copy-Item "$Fixtures\unsigned\$((Get-ChildItem "$Fixtures\unsigned\*.exe").Name)" $exeIn -Force
  post 1
  Start-Sleep -Seconds 3
  if (crosshair) { fail 'the swapped exe started'; crosshair | Stop-Process -Force } else { "  not started (good)" }
  shot-notch '2-refused-start'
  $lines = new-log-lines | Select-String 'Refused to start|addon crosshair'
  $lines | ForEach-Object { "  log: $_" }
  if (-not ($lines -match 'Refused to start')) { fail 'no refusal in the log' }
  post 0; post 4
  if (-not (wait-for 'folder removed' 8 { -not (Test-Path $dir) })) { $fails++ }

  foreach ($bad in 'tampered', 'badhash', 'unsigned') {
    "3. refuse the $bad catalogue"
    start-brim $bad
    post 3
    Start-Sleep -Seconds 5
    shot-notch "3-$bad"
    if (Test-Path $exeIn) { fail "an exe was left in place" }
    if (Test-Path $record) { fail "it was recorded as installed" }
    if (Test-Path "$dir\download.tmp") { fail "the download was left behind" }
    $lines = new-log-lines | Select-String 'refused the download|not added'
    $lines | ForEach-Object { "  log: $_" }
    if (-not $lines) { fail 'no refusal in the log' }
    post 1; Start-Sleep -Seconds 2
    if (crosshair) { fail 'it started anyway'; crosshair | Stop-Process -Force }
    post 4; Start-Sleep -Seconds 1
  }
} finally {
  Get-Process brim, brim-crosshair -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Sleep -Milliseconds 500
  Copy-Item $backup $settings -Force; Remove-Item $backup
  Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
  if (Test-Path $aside) { Move-Item $aside $dir }
  Remove-Item $floor -ErrorAction SilentlyContinue
  if (Test-Path $floorAside) { Move-Item $floorAside $floor }
  Remove-Item $run -Recurse -Force -ErrorAction SilentlyContinue
}
"shots in $shots"
if ($fails) { "FAILED: $fails"; exit 1 } else { 'PASS' }
