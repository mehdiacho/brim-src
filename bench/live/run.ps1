# Runs one live test at a time across every checkout and session on this PC. Live tests kill and
# restart Brim and swap settings.txt, so two at once wreck each other (and Mehdi's settings). This
# takes a machine-wide lock, waits its turn if another test holds it, runs the script, and lets go.
# A test that crashes or is killed lets go too: Windows hands an abandoned lock to the next one.
#   bench\live\run.ps1 tabs-test.ps1 '-Baseline -Pages 0,2'   (the test's own arguments as one string)
param([Parameter(Mandatory, Position = 0)][string]$Script, [Parameter(Position = 1)][string]$With = '', [int]$WaitMinutes = 45)
$ErrorActionPreference = 'Stop'
$path = if (Test-Path $Script) { (Resolve-Path $Script).Path } else { Join-Path $PSScriptRoot $Script }
if (-not (Test-Path $path)) { throw "no live test $Script" }
$owner = "$env:LOCALAPPDATA\Brim\live-test.owner"
$lock = [System.Threading.Mutex]::new($false, 'Global\BrimLiveTest')
$held = $false
try {
  try { $held = $lock.WaitOne(0) } catch [System.Threading.AbandonedMutexException] { $held = $true }
  if (-not $held) {
    $who = if (Test-Path $owner) { Get-Content $owner -Raw } else { 'another test' }
    "Waiting for the live-test lock, held by: $($who.Trim())"
    try { $held = $lock.WaitOne([TimeSpan]::FromMinutes($WaitMinutes)) } catch [System.Threading.AbandonedMutexException] { $held = $true }
    if (-not $held) { throw "gave up after $WaitMinutes min waiting for the live-test lock" }
  }
  "$(Split-Path $path -Leaf) from $(Split-Path (Split-Path $PSScriptRoot)) since $(Get-Date -Format 'HH:mm:ss') (pid $PID)" | Set-Content $owner
  $env:BRIM_LIVE_HELD = '1'
  & ([scriptblock]::Create("& '$path' $With"))
} finally {
  Remove-Item Env:BRIM_LIVE_HELD -ErrorAction SilentlyContinue
  if ($held) { Remove-Item $owner -ErrorAction SilentlyContinue; $lock.ReleaseMutex() }
  $lock.Dispose()
}
