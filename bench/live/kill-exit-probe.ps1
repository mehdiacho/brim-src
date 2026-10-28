# Why a force-killed Brim takes seconds to go. For each round: start Brim (settings as they are,
# backed up and restored anyway), let it settle, list its threads with the module each started in,
# kill it, then every 250 ms list the threads still there until the process is gone. Prints how
# long each took and which threads were last to go. Nothing is clicked or changed.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [int]$Rounds = 3, [int]$Settle = 10)
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class P {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
}
'@
$settings = "$env:LOCALAPPDATA\Brim\settings.txt"
$backup = Join-Path $PSScriptRoot 'settings.txt.bak'
function brim-pid { $h = [P]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { return 0 }; $p = 0; [P]::GetWindowThreadProcessId($h, [ref]$p) | Out-Null; $p }
function stop-all { $p = Get-Process brim -ErrorAction SilentlyContinue; $p | Stop-Process -Force; $p | Wait-Process -Timeout 60 -ErrorAction SilentlyContinue }
# The module a thread started in, from the modules listed while Brim was alive.
function module-of($addr, $mods) {
  $a = [int64]$addr
  foreach ($m in $mods) { if ($a -ge $m.Base -and $a -lt $m.Base + $m.Size) { return '{0}+0x{1:x}' -f $m.Name, ($a - $m.Base) } }
  '0x{0:x}' -f $a
}
function threads($p, $mods) {
  $p.Refresh()
  foreach ($t in $p.Threads) {
    $wait = try { "$($t.WaitReason)" } catch { '' }
    '{0,6} {1,-12} {2,-16} {3}' -f $t.Id, $t.ThreadState, $wait, (module-of $t.StartAddress $mods)
  }
}
Copy-Item $settings $backup -Force
try {
  for ($r = 1; $r -le $Rounds; $r++) {
    "=== round $r"
    stop-all
    Start-Process $Exe
    for ($i = 0; $i -lt 100 -and (brim-pid) -eq 0; $i++) { Start-Sleep -Milliseconds 250 }
    $id = brim-pid; if (-not $id) { 'Brim did not start'; continue }
    Start-Sleep -Seconds $Settle
    $p = Get-Process -Id $id
    $mods = @($p.Modules | ForEach-Object { [pscustomobject]@{ Name = $_.ModuleName; Base = [int64]$_.BaseAddress; Size = [int64]$_.ModuleMemorySize } })
    "--- alive: $($p.Threads.Count) threads"
    threads $p $mods
    $killed = Get-Date
    Stop-Process -Id $id -Force
    $last = ''
    while (-not $p.HasExited) {
      $now = (threads $p $mods) -join "`n"
      if ($now -ne $last) { "--- {0:n2} s after the kill" -f ((Get-Date) - $killed).TotalSeconds; $now; $last = $now }
      Start-Sleep -Milliseconds 250
      if (((Get-Date) - $killed).TotalSeconds -gt 60) { 'still there after 60 s'; break }
    }
    "gone {0:n2} s after the kill" -f ((Get-Date) - $killed).TotalSeconds
    stop-all
  }
} finally {
  stop-all
  Copy-Item $backup $settings -Force; Remove-Item $backup
}
