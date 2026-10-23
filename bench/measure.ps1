# Sample a process's steady-state cost: CPU over a window, per-thread CPU, memory, threads, GPU.
# Usage: pwsh bench/measure.ps1 -Name notch [-Seconds 15] [-Warmup 6]
param(
    [Parameter(Mandatory)] [string] $Name,
    [int] $Seconds = 15,
    [int] $Warmup = 6
)

$p = Get-Process $Name -ErrorAction Stop | Select-Object -First 1
Start-Sleep -Seconds $Warmup
$p.Refresh()

$threads0 = @{}
foreach ($t in $p.Threads) { try { $threads0[$t.Id] = $t.TotalProcessorTime.TotalMilliseconds } catch {} }
$cpu0 = $p.TotalProcessorTime.TotalMilliseconds

# GPU engine utilisation for this pid, sampled once a second across the window.
$gpuJob = Start-Job -ArgumentList $p.Id, $Seconds -ScriptBlock {
    param($procId, $secs)
    $samples = Get-Counter "\GPU Engine(pid_$($procId)_*)\Utilization Percentage" -SampleInterval 1 -MaxSamples $secs -ErrorAction SilentlyContinue
    $per = foreach ($s in $samples) { ($s.CounterSamples | Measure-Object CookedValue -Sum).Sum }
    if ($per) { ($per | Measure-Object -Average).Average } else { $null }
}

Start-Sleep -Seconds $Seconds
$p.Refresh()
$cpu1 = $p.TotalProcessorTime.TotalMilliseconds

$perThread = foreach ($t in $p.Threads) {
    try {
        $before = if ($threads0.ContainsKey($t.Id)) { $threads0[$t.Id] } else { 0 }
        [pscustomobject]@{ Tid = $t.Id; MsPerSec = [math]::Round(($t.TotalProcessorTime.TotalMilliseconds - $before) / $Seconds, 1) }
    } catch {}
}
$gpu = Receive-Job $gpuJob -Wait -AutoRemoveJob

[pscustomobject]@{
    Process        = "$Name ($($p.Id))"
    CpuMsPerSec    = [math]::Round(($cpu1 - $cpu0) / $Seconds, 1)
    CorePercent    = [math]::Round(($cpu1 - $cpu0) / $Seconds / 10, 2)
    PrivateMB      = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
    WorkingSetMB   = [math]::Round($p.WorkingSet64 / 1MB, 1)
    Threads        = $p.Threads.Count
    Handles        = $p.HandleCount
    GpuPercent     = if ($null -ne $gpu) { [math]::Round($gpu, 2) } else { 'n/a' }
} | Format-List

"Busiest threads (ms CPU per second):"
$perThread | Sort-Object MsPerSec -Descending | Select-Object -First 5 | Format-Table -AutoSize
