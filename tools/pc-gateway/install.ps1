# Installs the PC gateway (docs/PC-GATEWAY.md) on Mehdi's PC. Run it on purpose, from the checkout
# whose gateway you want: the scheduled task runs the INSTALLED copy in
# X:\Projects\brim-tests\gateway\bin, so merging a change to phase3 changes nothing until this runs
# again.
#   tools\pc-gateway\install.ps1              copy the scripts, make the labels, register the task
#   tools\pc-gateway\install.ps1 -NoTask      copy the scripts only (to try poll.ps1 -DryRun by hand)
#   tools\pc-gateway\install.ps1 -Uninstall   remove the scheduled task (files and state stay)
# No admin rights needed: the task runs as Mehdi, only while he is signed in.
param([switch]$Uninstall, [switch]$NoTask, [switch]$NoLabels)
$ErrorActionPreference = 'Stop'
$taskName = 'BrimPcGateway'
$root = 'X:\Projects\brim-tests\gateway'
$bin = Join-Path $root 'bin'

if ($Uninstall) {
  if (Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue) {
    Unregister-ScheduledTask -TaskName $taskName -Confirm:$false
    "Removed the scheduled task $taskName. Files in $root are left as they are."
  } else { "No scheduled task $taskName." }
  return
}

$src = $PSScriptRoot
$repo = Split-Path (Split-Path $src)
foreach ($d in @($root, $bin, "$bin\vm", "$root\state", "$root\jobs", "$root\log")) { New-Item -ItemType Directory $d -Force | Out-Null }

# The gateway's own scripts, plus the runners it calls. vm-run.ps1 and restore-brim.ps1 come from
# this checkout too, so a branch under test can't change how the gateway drives the VM or restores
# Mehdi's Brim. The test script itself always comes from the commit under test.
Copy-Item "$src\lib.ps1", "$src\poll.ps1", "$src\job.ps1", "$src\ask-settings.json", "$src\pcjob" $bin -Force
Copy-Item "$repo\bench\vm\vm-run.ps1", "$repo\bench\vm\vm-start.ps1", "$repo\bench\vm\vm-go.ps1" "$bin\vm" -Force
Copy-Item "$repo\bench\live\restore-brim.ps1" $bin -Force
# vm-run.ps1 falls back to <its repo>\bench\live\run.ps1 when a test's folder has none.
New-Item -ItemType Directory "$root\bench\live" -Force | Out-Null
Copy-Item "$repo\bench\live\run.ps1" "$root\bench\live\" -Force
$sha = (git -C $repo rev-parse HEAD)
"installed from $repo at $sha on $(Get-Date -Format 'yyyy-MM-dd HH:mm')" | Set-Content "$bin\INSTALLED.txt"
"Copied the gateway to $bin ($sha)"

# The clone jobs build from. ssh, like Mehdi's own remotes.
if (-not (Test-Path "$root\repo\.git")) {
  git clone --quiet --no-checkout git@github.com:mehdiacho/brim-src.git "$root\repo"
  if ($LASTEXITCODE) { throw 'git clone failed' }
  "Cloned brim-src to $root\repo"
}

& powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$bin\poll.ps1" -SelfTest
if ($LASTEXITCODE) { throw 'the self-test failed; not registering the task' }

if (-not $NoLabels) {
  $labels = @(
    @('pc-request', '0E8A16', 'A job for the PC gateway (docs/PC-GATEWAY.md)'),
    @('pc-queued', 'FBCA04', 'PC gateway: waiting for a gate'),
    @('pc-running', '1D76DB', 'PC gateway: running now'),
    @('pc-done', '0E8A16', 'PC gateway: finished, result posted'),
    @('pc-failed', 'B60205', 'PC gateway: the job could not finish'),
    @('pc-rejected', 'B60205', 'PC gateway: the request was invalid'),
    @('pc-needs-mehdi', 'D93F0B', 'PC gateway: needs Mehdi at the PC')
  )
  foreach ($l in $labels) {
    gh label create $l[0] --repo mehdiacho/brim-src --color $l[1] --description $l[2] --force | Out-Null
  }
  'Labels are in place on brim-src.'
}

if ($NoTask) { 'Not registering the task (-NoTask).'; return }

# conhost --headless keeps a window from flashing up every 3 minutes.
$ps = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$action = New-ScheduledTaskAction -Execute "$env:SystemRoot\System32\conhost.exe" -Argument "--headless `"$ps`" -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$bin\poll.ps1`"" -WorkingDirectory $root
$every = New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(1) -RepetitionInterval (New-TimeSpan -Minutes 3)
$logon = New-ScheduledTaskTrigger -AtLogOn -User "$env:USERDOMAIN\$env:USERNAME"
$who = New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive -RunLevel Limited
# One pass at a time. A pass runs one job (poll.ps1 -MaxJobs defaults to 1), so it lasts at most the
# largest JobLimit (ask, 240 min) plus GitHub and clean-up time; the limit sits well above that, so
# Task Scheduler never stops a pass in the middle of a job.
$settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -ExecutionTimeLimit (New-TimeSpan -Hours 5) `
  -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable -Hidden
Register-ScheduledTask -TaskName $taskName -Action $action -Trigger @($every, $logon) -Principal $who -Settings $settings `
  -Description 'Brim PC gateway: runs build, test, live and ask jobs requested on brim-src issues (docs/PC-GATEWAY.md).' -Force | Out-Null
"Registered ${taskName}: every 3 minutes and at logon, as $env:USERNAME, only while signed in."
"Pause it with: New-Item $root\paused.txt   Resume: Remove-Item $root\paused.txt"
