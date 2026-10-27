# Alternate between builds/apps, measuring each alone, and report medians.
# Hybrid P/E-core laptops make single samples noisy, so run several rounds.
# It kills and restarts Brim, so it takes turns with live tests: bench\liveun.ps1 ..\compare.ps1 '-Rounds 3'
param(
    [int] $Rounds = 3,
    [int] $Seconds = 15,
    [int] $Warmup = 6,
    [hashtable] $Targets = [ordered]@{
        nusa  = "$env:LOCALAPPDATA\Programs\Nusa\nusa.exe"
        brim  = "$PSScriptRoot\..\target\release\brim.exe"
    }
)
if (-not $env:BRIM_LIVE_HELD) { throw 'Run benchmarks through bench\liveun.ps1, which makes them take turns.' }

function Stop-All { foreach ($n in $Targets.Keys) { Get-Process $n -ErrorAction SilentlyContinue | Stop-Process -Force }; Start-Sleep -Milliseconds 800 }

function Measure-One([string] $name) {
    $p = Get-Process $name -ErrorAction Stop | Select-Object -First 1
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
    $cs = Get-Counter "\Thread($name*)\Context Switches/sec" -SampleInterval $Seconds -MaxSamples 1 -ErrorAction SilentlyContinue
    $p.Refresh()
    $c1 = $p.TotalProcessorTime.TotalMilliseconds
    $top = foreach ($t in $p.Threads) { try { ($t.TotalProcessorTime.TotalMilliseconds - $t0[$t.Id]) / $Seconds } catch {} }
    $top = $top | Sort-Object -Descending | Select-Object -First 2
    [pscustomobject]@{
        Name      = $name
        CpuMs     = ($c1 - $c0) / $Seconds
        Thread1   = $top[0]
        Thread2   = $top[1]
        Wakeups   = ($cs.CounterSamples | Measure-Object CookedValue -Sum).Sum
        GpuPct    = Receive-Job $gpu -Wait -AutoRemoveJob
        PrivateMB = $p.PrivateMemorySize64 / 1MB
        Threads   = $p.Threads.Count
    }
}

function Median($xs) { $s = @($xs | Sort-Object); if ($s.Count -eq 0) { return 0 }; $s[[int][math]::Floor(($s.Count - 1) / 2)] }

$all = @()
for ($r = 1; $r -le $Rounds; $r++) {
    foreach ($name in $Targets.Keys) {
        Stop-All
        Start-Process $Targets[$name]
        Start-Sleep -Seconds 1
        $m = Measure-One $name
        $m | Add-Member Round $r
        $all += $m
        Write-Host ("round {0} {1,-6} cpu {2,6:N1} ms/s  t1 {3,5:N1}  t2 {4,5:N1}  wake {5,5:N0}/s  gpu {6,5:N2}%" -f $r, $name, $m.CpuMs, $m.Thread1, $m.Thread2, $m.Wakeups, $m.GpuPct)
    }
}
Stop-All

"`nMedians over $Rounds rounds ($Seconds s each, $Warmup s warm-up):"
$all | Group-Object Name | ForEach-Object {
    $g = $_.Group
    [pscustomobject]@{
        App            = $_.Name
        'CPU ms/s'     = [math]::Round((Median $g.CpuMs), 1)
        'Core %'       = [math]::Round((Median $g.CpuMs) / 10, 2)
        'Top thread'   = [math]::Round((Median $g.Thread1), 1)
        '2nd thread'   = [math]::Round((Median $g.Thread2), 1)
        'Wakeups/s'    = [math]::Round((Median $g.Wakeups))
        'GPU %'        = [math]::Round((Median $g.GpuPct), 2)
        'Private MB'   = [math]::Round((Median $g.PrivateMB), 1)
        Threads        = Median $g.Threads
    }
} | Format-Table -AutoSize
