# The clips add-on (#36): on, about 12 s of the screen, save from Brim, check the file.
#
#   bench\live\run.ps1 clips-test.ps1 '-Exe <brim.exe>'
#
# brim-clips.exe must sit next to -Exe (the local-build path). Messages go to Brim's window only
# (WM_ADDON_SWITCH, as the Add-ons page does; lParam 6 runs the add-on's Save action), and no keys
# are sent anywhere. Steps:
#   1. clips on, with its own settings for the test (15 s, 1080p 60, not full-screen only, no key);
#   2. memory and CPU of brim-clips sampled every second for 12 s (no window is opened: the
#      foreground is left alone, and an unchanged screen still makes a full-length clip);
#   3. save: a new MP4 must appear in Videos\Brim clips, ffprobe must give it >= 9 s, and ffmpeg
#      must decode it without errors; the notch is shot for "Clip saved";
#   4. off: the process must be gone.
# settings.txt and the add-on's own settings are put back after; the test clip is moved into the
# shots folder, so nothing is left in Videos.
param(
    [string] $Exe = 'X:\Projects\brim\target\release\brim.exe'
)
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class C {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
}
'@
[C]::SetProcessDPIAware() | Out-Null
$scale = 1.5
$WM_ADDON_SWITCH = 0x8016   # WM_APP + 22: wParam the slot; lParam 0 off, 1 on, 6 run its first action
$CLIPS = 1
function brim { $h = [C]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function post($how) { [C]::PostMessageW((brim), $WM_ADDON_SWITCH, [IntPtr]$CLIPS, [IntPtr]$how) | Out-Null }
function clips { Get-Process brim-clips -ErrorAction SilentlyContinue }
$shots = Join-Path $PSScriptRoot 'clips'; New-Item -ItemType Directory -Force $shots | Out-Null
function shot-notch($name) {
  $r = New-Object C+RECT; [C]::GetWindowRect((brim), [ref]$r) | Out-Null
  $w = [int](700 * $scale); $h = [int](180 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $shots "$name.png")); $b.Dispose()
}
function wait-for($what, $secs, [scriptblock]$cond) {
  $t = [Diagnostics.Stopwatch]::StartNew()
  while ($t.Elapsed.TotalSeconds -lt $secs) { if (& $cond) { Write-Host "  $what after $([int]$t.Elapsed.TotalMilliseconds) ms"; return $true }; Start-Sleep -Milliseconds 100 }
  Write-Host "  FAIL: $what not within $secs s"; $false
}
if (-not (Test-Path (Join-Path (Split-Path $Exe) 'brim-clips.exe'))) { throw "brim-clips.exe isn't next to $Exe" }
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
$own = "$data\addons\clips\settings.txt"; $ownBackup = "$own.clips-test-bak"
$videos = Join-Path ([Environment]::GetFolderPath('MyVideos')) 'Brim clips'
$fails = 0
function fail($why) { Write-Host "  FAIL: $why"; $script:fails++ }

Copy-Item $settings $backup -Force
if (Test-Path $own) { Copy-Item $own $ownBackup -Force }
try {
  ((Get-Content $settings) | Where-Object { $_ -notlike 'addons=*' }) + 'addons=' | Set-Content $settings
  New-Item -ItemType Directory -Force (Split-Path $own) | Out-Null
  "length=0`nquality=1`nbitrate=1`ncursor=0`nfullscreen_only=0`nkey=3" | Set-Content $own
  $before = @(Get-ChildItem "$videos\*.mp4" -ErrorAction SilentlyContinue | ForEach-Object FullName)

  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  $env:BRIM_LOG = '1'
  Start-Process $Exe
  Remove-Item Env:BRIM_LOG
  if (-not (wait-for 'Brim window' 10 { [C]::FindWindowW('BrimWindow', [NullString]::Value) -ne [IntPtr]::Zero })) { throw 'Brim did not start' }
  Start-Sleep -Seconds 2

  "1. clips on"
  post 1
  if (-not (wait-for 'running' 8 { clips })) { throw 'clips did not start' }

  "2. memory and CPU for 12 s"
  $p = clips; $cpu0 = $p.TotalProcessorTime; $t0 = Get-Date; $peak = 0; $samples = @()
  for ($i = 0; $i -lt 12; $i++) {
    Start-Sleep -Seconds 1; $p.Refresh()
    $mb = [math]::Round($p.PrivateMemorySize64 / 1MB); $samples += $mb; if ($mb -gt $peak) { $peak = $mb }
  }
  $cpu = ($p.TotalProcessorTime - $cpu0).TotalSeconds / ((Get-Date) - $t0).TotalSeconds / [Environment]::ProcessorCount * 100
  "  private MB each second: $($samples -join ' ')"
  "  peak $peak MB, CPU $([math]::Round($cpu, 1)) % of the machine"
  if ($peak -gt 400) { fail "memory above 400 MB" }
  if ($cpu -gt 15) { fail "CPU above 15 %" }

  "3. save"
  post 6
  $clip = $null
  if (wait-for 'clip written' 20 { $script:clip = Get-ChildItem "$videos\*.mp4" -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.FullName } | Select-Object -First 1; $script:clip -and $script:clip.Length -gt 0 }) {
    Start-Sleep -Milliseconds 700; shot-notch '3-saved'
    Start-Sleep -Seconds 1
    $kept = Join-Path $shots $clip.Name
    Move-Item $clip.FullName $kept -Force
    $duration = [double](& ffprobe -v error -show_entries format=duration -of csv=p=0 $kept)
    $video = & ffprobe -v error -select_streams v:0 -show_entries stream=codec_name,width,height,r_frame_rate -of compact=p=0 $kept
    "  $($clip.Name): $([math]::Round($duration, 2)) s, $video"
    if ($duration -lt 9) { fail "only $duration s" }
    $errors = (& ffmpeg -v error -i $kept -f null - 2>&1 | Measure-Object).Count
    "  decode errors: $errors"
    if ($errors) { fail 'the clip has decode errors' }
  } else { $fails++ }

  "4. off"
  post 0
  if (-not (wait-for 'stopped' 6 { -not (clips) })) { $fails++ }
} finally {
  Get-Process brim, brim-clips -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Sleep -Milliseconds 500
  Copy-Item $backup $settings -Force; Remove-Item $backup
  if (Test-Path $ownBackup) { Move-Item $ownBackup $own -Force } else { Remove-Item $own -ErrorAction SilentlyContinue }
}
"shots in $shots"
if ($fails) { "FAILED: $fails"; exit 1 } else { 'PASS' }
