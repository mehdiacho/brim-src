# Runs one live test inside Brim's test VM on the NAS instead of on Mehdi's PC (docs/NAS-TESTING.md).
# It ships the brim.exe and the bench\live folder the test comes from, runs the test on the VM's
# desktop through bench\live\run.ps1, and brings back the log plus every file the test wrote.
#   bench\vm\vm-run.ps1 aside-test.ps1
#   bench\vm\vm-run.ps1 X:\Projects\brim-wt\foo\bench\live\tabs-test.ps1 '-Pages 0,2' -Exe X:\Projects\brim-wt\foo\target\release\brim.exe
param(
  [Parameter(Mandatory, Position = 0)][string]$Script,
  [Parameter(Position = 1)][string]$With = '',
  [string]$Exe = '',
  [string]$Out = '',
  [int]$TimeoutMinutes = 30,
  [string]$Vm = 'brimvm',
  [switch]$KeepAndroid
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot)
$path = if (Test-Path $Script) { (Resolve-Path $Script).Path } else { Join-Path $repo "bench\live\$Script" }
if (-not (Test-Path $path)) { throw "no live test $Script" }
$live = Split-Path $path
$tree = Split-Path (Split-Path $live)
if (-not $Exe) { $Exe = Join-Path $tree 'target\release\brim.exe' }
if (-not (Test-Path $Exe)) { throw "no brim.exe at $Exe" }
$name = Split-Path $path -Leaf
if (-not $Out) { $Out = "X:\Projects\brim-tests\shots\vm-$(Get-Date -Format 'yyyyMMdd-HHmmss')-$([IO.Path]::GetFileNameWithoutExtension($name))" }

# Lay the files out as they sit on the PC, so the scripts' X:\ paths work once the VM maps X:.
$stage = Join-Path $env:TEMP "brim-vm-$PID"
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
$brim = New-Item -ItemType Directory "$stage\x\Projects\brim"
New-Item -ItemType Directory "$brim\target\release", "$brim\bench" | Out-Null
Copy-Item $Exe "$brim\target\release\brim.exe"
robocopy $live "$brim\bench\live" /E /XF *.png *.gif *.mp4 /NFL /NDL /NJH /NJS /NP | Out-Null
if (-not (Test-Path "$brim\bench\live\run.ps1")) { Copy-Item "$repo\bench\live\run.ps1" "$brim\bench\live\" }
if (Test-Path "$tree\packaging") { robocopy "$tree\packaging" "$brim\packaging" AppxManifest.xml *.png /S /NFL /NDL /NJH /NJS /NP | Out-Null }
$tests = 'X:\Projects\brim-tests'
if (Test-Path $tests) {
  # The baseline is Mehdi's real settings: his secret calendar link, his location and his paths
  # stay on the PC.
  New-Item -ItemType Directory "$stage\x\Projects\brim-tests" -Force | Out-Null
  Get-Content "$tests\settings.baseline.txt" | Where-Object { $_ -notmatch '^(mod\.calendar\.url|mod\.weather\.|mod\.dock\.items)' } |
    Set-Content "$stage\x\Projects\brim-tests\settings.baseline.txt"
  if (Test-Path "$tests\fixtures") { robocopy "$tests\fixtures" "$stage\x\Projects\brim-tests\fixtures" /E /NFL /NDL /NJH /NJS /NP | Out-Null } }
Compress-Archive "$stage\x\*" "$stage\in.zip"

# One test at a time in the VM, whoever asks (the tester, the PC gateway).
$lock = New-Object Threading.Mutex($false, 'Global\BrimVmTest')
try { $held = $lock.WaitOne([TimeSpan]::FromMinutes($TimeoutMinutes)) } catch [Threading.AbandonedMutexException] { $held = $true }
if (-not $held) { throw "the VM is still busy with another test after $TimeoutMinutes min" }

# The NAS is short on memory, so Mehdi's Android emulator pauses while the VM runs a test.
$paused = $false
if (-not $KeepAndroid) {
  $paused = (ssh -o LogLevel=ERROR nassync "docker ps -q -f name=^android$") -as [bool]
  if ($paused) { 'Pausing the android emulator container'; ssh -o LogLevel=ERROR nassync 'docker stop -t 30 android' | Out-Null }
}
try {
  "Sending $name and $([math]::Round((Get-Item $Exe).Length / 1MB, 1)) MB brim.exe to $Vm"
  scp -q "$stage\in.zip" "$PSScriptRoot\vm-start.ps1" "$PSScriptRoot\vm-go.ps1" "${Vm}:C:/brim-tests/"
  if ($LASTEXITCODE) { throw "couldn't reach $Vm (is the brim-winvm container up?)" }
  # Empty arguments don't survive the trip through ssh, so -WithB64 goes only when there's something to pass.
  $withArg = if ($With) { ' -WithB64 ' + [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($With)) } else { '' }
  ssh $Vm "powershell -NoProfile -ExecutionPolicy Bypass -File C:\brim-tests\vm-start.ps1 -Script $name -TimeoutMinutes $TimeoutMinutes$withArg"
  $code = $LASTEXITCODE
} finally {
  if ($paused) { 'Starting the android emulator container again'; ssh -o LogLevel=ERROR nassync 'docker start android' | Out-Null }
  New-Item -ItemType Directory $Out -Force | Out-Null
  scp -q "${Vm}:C:/brim-tests/result.zip" "$stage\result.zip"
  $fetched = -not $LASTEXITCODE
  $lock.ReleaseMutex()
}
if ($fetched) { Expand-Archive "$stage\result.zip" $Out -Force; "Results in $Out" }
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
exit $code
