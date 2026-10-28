# CPU, wake-ups and GPU of each target in three states: resting (nothing playing), music playing
# (a silent track through bench\silent-music.ps1) and the panel held open under the pointer.
# Targets run one at a time, alternating, for -Rounds rounds; then medians per state and target.
# Brim's settings.txt is backed up and restored, and the pointer is put back where it was.
#   bench\live\run.ps1 perf-test.ps1 '-Rounds 5'
# Each target's process name is its file name, so copy builds to distinct names
# (bench\bin\brimpar.exe, bench\bin\brimopt.exe).
# -Log starts each one with BRIM_LOG and keeps its fps lines from each round in <Out>.log: they say
# what each frame was drawn for. Logging costs a little, so leave it off for the table's numbers.
param(
  [int]$Rounds = 5, [int]$Seconds = 15, [int]$Warmup = 6,
  [string[]]$States = @('rest', 'music', 'open'),
  [string[]]$Exes = @("$env:LOCALAPPDATA\Programs\Nusa\nusa.exe", "$PSScriptRoot\..\bin\brimpar.exe", "$PSScriptRoot\..\bin\brimopt.exe"),
  [string]$Out = "$PSScriptRoot\perf\results.csv",
  [switch]$Log
)
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class P {
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
}
'@
[P]::SetProcessDPIAware() | Out-Null
$names = $Exes | ForEach-Object { [IO.Path]::GetFileNameWithoutExtension($_) }
$all = @($names) + 'brim'
function Stop-All { foreach ($n in $all) { Get-Process $n -ErrorAction SilentlyContinue | Stop-Process -Force }; Start-Sleep -Milliseconds 1200 }
$data = "$env:LOCALAPPDATA\Brim"; $settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'perf-settings.txt.bak'
$home0 = New-Object P+POINT; [P]::GetCursorPos([ref]$home0) | Out-Null
# The resting notch's middle, at the top centre of the primary screen.
$top = @([int]([P]::GetSystemMetrics(0) / 2), 6)
$music = $null
function Measure-One([string]$name, [string]$state) {
  $p = Get-Process $name -ErrorAction Stop | Select-Object -First 1
  if ($state -eq 'open') { [P]::SetCursorPos($top[0], $top[1]) | Out-Null; [P]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero) }
  Start-Sleep -Seconds $Warmup
  $p.Refresh()
  $t0 = @{}; foreach ($t in $p.Threads) { try { $t0[$t.Id] = $t.TotalProcessorTime.TotalMilliseconds } catch {} }
  $c0 = $p.TotalProcessorTime.TotalMilliseconds
  $gpu = Start-Job -ArgumentList $p.Id, $Seconds -ScriptBlock {
    param($procId, $secs)
    $s = Get-Counter "\GPU Engine(pid_$($procId)_*)\Utilization Percentage" -SampleInterval 1 -MaxSamples $secs -ErrorAction SilentlyContinue
    $per = foreach ($x in $s) { ($x.CounterSamples | Measure-Object CookedValue -Sum).Sum }
    if ($per) { ($per | Measure-Object -Average).Average } else { 0 }
  }
  $cs = Start-Job -ArgumentList $name, $Seconds -ScriptBlock {
    param($n, $secs)
    $c = Get-Counter "\Thread($n*)\Context Switches/sec" -SampleInterval $secs -MaxSamples 1 -ErrorAction SilentlyContinue
    ($c.CounterSamples | Measure-Object CookedValue -Sum).Sum
  }
  $sw = [Diagnostics.Stopwatch]::StartNew()
  while ($sw.Elapsed.TotalSeconds -lt $Seconds) {
    Start-Sleep -Milliseconds 2000
    # A real move of no distance keeps the panel from closing for want of input.
    if ($state -eq 'open') { [P]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero) }
  }
  $secs = $sw.Elapsed.TotalSeconds
  $p.Refresh()
  $c1 = $p.TotalProcessorTime.TotalMilliseconds
  $top2 = foreach ($t in $p.Threads) { try { ($t.TotalProcessorTime.TotalMilliseconds - $t0[$t.Id]) / $secs } catch {} }
  $top2 = @($top2 | Sort-Object -Descending | Select-Object -First 2)
  [pscustomobject]@{
    State = $state; Name = $name
    CpuMs = ($c1 - $c0) / $secs; Thread1 = $top2[0]; Thread2 = $top2[1]
    Wakeups = Receive-Job $cs -Wait -AutoRemoveJob
    GpuPct = Receive-Job $gpu -Wait -AutoRemoveJob
    PrivateMB = $p.PrivateMemorySize64 / 1MB; Threads = $p.Threads.Count
  }
}
function Median($xs) { $s = @($xs | Sort-Object); if ($s.Count -eq 0) { return 0 }; $s[[int][math]::Floor(($s.Count - 1) / 2)] }
New-Item -ItemType Directory (Split-Path $Out) -Force | Out-Null
Copy-Item $settings $backup -Force
$rows = @()
try {
  # Default spot (top centre), hover to open, and the bell style so no banner covers the panel.
  ((Get-Content $backup) | Where-Object { $_ -notmatch '^(notch_edge|notch_x|open_on|toast_style)=' }) + 'toast_style=bell' | Set-Content $settings
  foreach ($state in $States) {
    if ($state -eq 'music') { $music = Start-Process powershell -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "$PSScriptRoot\..\silent-music.ps1" -WindowStyle Hidden -PassThru; Start-Sleep -Seconds 4 }
    for ($r = 1; $r -le $Rounds; $r++) {
      for ($i = 0; $i -lt $Exes.Count; $i++) {
        Stop-All
        [P]::SetCursorPos($home0.X, [math]::Max($home0.Y, 300)) | Out-Null
        # One only just killed can still hold Brim's single-instance lock, so the new one quits;
        # start it again until it stays.
        $logFile = "$data\brim.log"; $from = if (Test-Path $logFile) { (Get-Item $logFile).Length } else { 0 }
        if ($Log) { $env:BRIM_LOG = '1' }
        for ($try = 0; $try -lt 10; $try++) {
          $proc = Start-Process $Exes[$i] -PassThru; Start-Sleep -Seconds 2
          if (-not $proc.HasExited) { break }
        }
        Remove-Item Env:BRIM_LOG -ErrorAction SilentlyContinue
        $m = Measure-One $names[$i] $state
        if ($Log -and (Test-Path $logFile)) {
          $fs = [IO.File]::Open($logFile, 'Open', 'Read', 'ReadWrite'); $fs.Seek($from, 'Begin') | Out-Null
          $new = (New-Object IO.StreamReader $fs).ReadToEnd(); $fs.Close()
          "== $state round $r $($names[$i])" | Add-Content "$Out.log"
          $new -split "`n" | Where-Object { $_ -match ' fps ' } | Add-Content "$Out.log"
        }
        $m | Add-Member Round $r
        $rows += $m
        Write-Host ("{0,-5} round {1} {2,-8} cpu {3,6:N1} ms/s  t1 {4,5:N1}  t2 {5,5:N1}  wake {6,5:N0}/s  gpu {7,5:N2}%" -f $state, $r, $names[$i], $m.CpuMs, $m.Thread1, $m.Thread2, $m.Wakeups, $m.GpuPct)
      }
    }
    if ($music) { Stop-Process -Id $music.Id -Force -ErrorAction SilentlyContinue; $music = $null }
  }
} finally {
  Stop-All
  if ($music) { Stop-Process -Id $music.Id -Force -ErrorAction SilentlyContinue }
  Copy-Item $backup $settings -Force; Remove-Item $backup
  [P]::SetCursorPos($home0.X, $home0.Y) | Out-Null
}
$rows | Export-Csv $Out -NoTypeInformation
"`nMedians over $Rounds rounds ($Seconds s each, $Warmup s warm-up):"
$rows | Group-Object State, Name | ForEach-Object {
  $g = $_.Group
  [pscustomobject]@{
    State = $g[0].State; App = $g[0].Name
    'CPU ms/s' = [math]::Round((Median $g.CpuMs), 1)
    'Top thread' = [math]::Round((Median $g.Thread1), 1)
    '2nd thread' = [math]::Round((Median $g.Thread2), 1)
    'Wakeups/s' = [math]::Round((Median $g.Wakeups))
    'GPU %' = [math]::Round((Median $g.GpuPct), 2)
    'Private MB' = [math]::Round((Median $g.PrivateMB), 1)
    Threads = Median $g.Threads
  }
} | Format-Table -AutoSize
