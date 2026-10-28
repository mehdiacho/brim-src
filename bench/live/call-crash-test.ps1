# #47: a call stays in the notch only while its app runs. Fakes two "in use" mic records in the
# privacy consent store (HKCU, NonPackaged): one for a stand-in app that is running (a copy of
# ping.exe named BrimCallTest.exe in %TEMP%\BrimTest), one for an app that isn't running at all (as
# after a crash before Brim started). Brim must count only the first; then the stand-in is killed
# without the record changing, as a crash leaves it, and the call must go within 10 s. Reads
# Brim's "capture:" log lines; shots call-crash-*.png. Removes everything it made and restores
# settings.txt.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe')
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class C {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
}
'@
[C]::SetProcessDPIAware() | Out-Null
function brim { [C]::FindWindowW('BrimWindow', [NullString]::Value) }
function shot($name) {
  $r = New-Object C+RECT; [C]::GetWindowRect((brim), [ref]$r) | Out-Null
  $b = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T); $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $PSScriptRoot "call-crash-$name.png")); $b.Dispose()
}
$fails = 0
function check($what, $ok) { if ($ok) { "PASS  $what" } else { "FAIL  $what"; $script:fails++ } }
function wait-for($seconds, $cond) { $end = (Get-Date).AddSeconds($seconds); while ((Get-Date) -lt $end) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 250 }; [bool](& $cond) }
$data = "$env:LOCALAPPDATA\Brim"; $log = "$data\brim.log"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
# The newest "capture:" line Brim logged since it started.
function capture { Get-Content $log | Select-Object -Skip $script:from | Where-Object { $_ -match ' capture: ' } | Select-Object -Last 1 }
$store = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone\NonPackaged'
$standins = Join-Path $env:TEMP 'BrimTest'
$live = "$store\$("$standins\BrimCallTest.exe".Replace('\', '#'))"
$ghost = "$store\C:#BrimTest#GhostCall.exe"
$standin = $null
Copy-Item $settings $backup -Force
try {
  New-Item $standins -ItemType Directory -Force | Out-Null
  Copy-Item "$env:windir\System32\PING.EXE" "$standins\BrimCallTest.exe" -Force
  $standin = Start-Process "$standins\BrimCallTest.exe" -ArgumentList '-n', '3600', '127.0.0.1' -WindowStyle Hidden -PassThru
  foreach ($k in $live, $ghost) {
    New-Item -Path $k -Force | Out-Null
    New-ItemProperty -Path $k -Name LastUsedTimeStart -PropertyType QWord -Value ([DateTime]::UtcNow.AddSeconds(-75).ToFileTimeUtc()) -Force | Out-Null
    New-ItemProperty -Path $k -Name LastUsedTimeStop -PropertyType QWord -Value 0 -Force | Out-Null
  }
  $p = Get-Process brim -ErrorAction SilentlyContinue; $p | Stop-Process -Force; $p | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue
  ((Get-Content $backup) | Where-Object { $_ -notlike 'live_calls=*' }) + 'live_calls=1' | Set-Content $settings
  $script:from = @(Get-Content $log -ErrorAction SilentlyContinue).Count
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  if (-not (wait-for 25 { (brim) -ne [IntPtr]::Zero })) { throw 'Brim did not start' }
  Start-Sleep -Seconds 4
  "  $(capture)"
  check 'only the running app counts: mic 1' ((capture) -match 'capture: mic 1 ')
  shot '1-call'
  $killed = Get-Date
  $standin | Stop-Process -Force; $standin | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
  check 'the call goes after its app is killed: mic 0' (wait-for 10 { (capture) -match 'capture: mic 0 ' })
  "  $(capture), {0:n1} s after the kill" -f ((Get-Date) - $killed).TotalSeconds
  Start-Sleep -Seconds 1.5; shot '2-gone'
} finally {
  foreach ($k in $live, $ghost) { Remove-Item -Path $k -Recurse -Force -ErrorAction SilentlyContinue }
  if ($standin) { $standin | Stop-Process -Force -ErrorAction SilentlyContinue; $standin | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue }
  Remove-Item $standins -Recurse -Force -ErrorAction SilentlyContinue
  $p = Get-Process brim -ErrorAction SilentlyContinue; $p | Stop-Process -Force; $p | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue
  Copy-Item $backup $settings -Force; Remove-Item $backup
}
if ($fails) { "FAILED: $fails" } else { 'ALL PASSED' }
