# Shared code for the PC gateway (docs/PC-GATEWAY.md): the request parser, the scrubber, the gates,
# a process runner with timeouts, and thin GitHub and git helpers. poll.ps1 and job.ps1 dot-source it.
# Windows PowerShell 5.1: no &&, no ternary, no ??. Keep this file ASCII.

$script:PcQuiet = $false

$script:PcCfg = @{
  Repo         = 'mehdiacho/brim-src'
  RepoUrl      = 'git@github.com:mehdiacho/brim-src.git'
  Root         = $(if ($env:BRIM_GATEWAY_ROOT) { $env:BRIM_GATEWAY_ROOT } else { 'X:\Projects\brim-tests\gateway' })
  # The ask agent's checkout lives OUTSIDE brim-tests: ask-settings.json denies Read on all of
  # brim-tests (the settings baseline, the gateway's state and logs), and a deny beats an allow.
  AskWt        = $(if ($env:BRIM_GATEWAY_ASKWT) { $env:BRIM_GATEWAY_ASKWT } else { 'X:\Projects\brim-gw-ask\ask' })
  MehdiExe     = 'X:\Projects\brim\target\release\brim.exe'
  Baseline     = 'X:\Projects\brim-tests\settings.baseline.txt'
  Vm           = 'brimvm'
  IdleMinutes  = 20
  JobsPerDay   = 30
  AsksPerDay   = 8
  # Minutes per step; the poller also bounds the whole job process (JobLimit).
  Timeouts     = @{ fetch = 10; build = 30; test = 30; live = 30; ask = 60; restore = 5 }
  # A live job builds and tests first, may wait up to 30 min for the test lock (vm-run.ps1 waits
  # for the VM lock itself, up to its own timeout), then runs. Every job may first clone and then
  # fetch (fetch each), so build and test leave room for both.
  JobLimit     = @{ build = 85; test = 60; live = 165; ask = 240 }
  # After the Claude CLI reports a usage or rate limit, ask jobs wait this long before trying again.
  AskHoldMinutes = 30
  # The shared cargo target dir is emptied once it grows past this.
  TargetMaxGB  = 30
  # Never handed to a build, a test, a live run or Mehdi's restarted Brim.
  ChildUnset   = @('BRIM_LOG', 'GH_TOKEN', 'GITHUB_TOKEN', 'CLAUDE_CODE_OAUTH_TOKEN', 'ANTHROPIC_API_KEY', 'BRIM_GW_ASK_TOKEN',
                   'BASH_DEFAULT_TIMEOUT_MS', 'BASH_MAX_TIMEOUT_MS')
  MaxComment   = 60000
  MaxUploadMB  = 20
  UploadExt    = @('.png', '.log', '.txt', '.md')
  StateLabels  = @('pc-running', 'pc-done', 'pc-failed', 'pc-rejected', 'pc-needs-mehdi')
  FeedbackMark = 'Sent from the feedback box in Brim'
  # brim-android (repo: brim-android): its own clone, outside brim-tests, for `test` jobs only.
  AndroidRepo  = 'mehdiacho/brim-android'
  AndroidUrl   = 'git@github.com:mehdiacho/brim-android.git'
  AndroidRoot  = $(if ($env:BRIM_GATEWAY_ANDROID) { $env:BRIM_GATEWAY_ANDROID } else { 'X:\Projects\brim-wt\gw-android' })
  # The workflow and artifact an `apk: ci:<branch>` comes from (checked against the repo 2026-10-31).
  AndroidCi    = 'ci.yml'
  AndroidArtifact = 'debug-apks'
  JavaHome     = 'C:\Program Files\Eclipse Adoptium\jdk-21.0.12.8-hotspot'
  AndroidSdk   = "$env:LOCALAPPDATA\Android\Sdk"
  # The NAS Android emulator (capability index: "Test an Android app without touching the phone").
  EmuSerial    = '192.168.0.2:5555'
  # ANDROID_SERIAL for every job that was not given a device: a bare `adb` call then fails instead of
  # reaching whichever device adb would pick (the phone, over wireless adb).
  NoAdbSerial  = 'pc-gateway-no-device'
}

function Get-PcPath([string]$Name) { Join-Path $script:PcCfg.Root $Name }

# Where a named job worktree lives. 'ask' is outside the gateway root (see AskWt); brim-android
# worktrees hang off their own clone.
function Get-PcWtPath([string]$Name, [string]$Repo = 'brim-src') {
  if ($Repo -eq 'brim-android') { return (Join-Path (Join-Path $script:PcCfg.AndroidRoot 'wt') $Name) }
  if ($Name -eq 'ask') { return $script:PcCfg.AskWt }
  return (Join-Path (Get-PcPath 'wt') $Name)
}

# Converts gh's JSON array output to a real array. On Windows PowerShell 5.1, @($json | ConvertFrom-Json)
# wraps the whole parsed array as ONE item; assigning to a variable first unrolls it.
# Streams the items; wrap the call in @() for a count.
function ConvertFrom-PcJsonList([string]$Json) {
  if ([string]::IsNullOrWhiteSpace($Json)) { return }
  $parsed = $Json | ConvertFrom-Json
  foreach ($x in @($parsed)) { if ($null -ne $x) { $x } }
}

# Runs a scriptblock up to $Tries times, $DelaySeconds apart, for flaky GitHub calls.
function Invoke-PcRetry([scriptblock]$Block, [int]$Tries = 3, [int]$DelaySeconds = 20, [string]$What = 'step') {
  for ($i = 1; $i -le $Tries; $i++) {
    try { return (& $Block) } catch {
      if ($i -ge $Tries) { throw }
      Write-PcLog "$What failed (try $i of $Tries), retrying: $($_.Exception.Message)"
      Start-Sleep -Seconds $DelaySeconds
    }
  }
}

# ---------------------------------------------------------------------------------------------
# Logging. One line per event, scrubbed by pattern (secret values are scrubbed too once loaded).

$script:PcSecrets = @()

function Write-PcLog([string]$Message) {
  $line = '{0} [{1}] {2}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $PID, ($Message -replace '[\r\n]+', ' | ')
  $line = Invoke-PcScrub -Text $line -Secrets $script:PcSecrets
  if (-not $line) { $line = '{0} [{1}] (log line dropped by the scrubber)' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $PID }
  if ($script:PcQuiet) { return }
  Write-Host $line
  try {
    $dir = Get-PcPath 'log'
    if (-not (Test-Path $dir)) { New-Item -ItemType Directory $dir -Force | Out-Null }
    $file = Join-Path $dir 'gateway.log'
    if ((Test-Path $file) -and (Get-Item $file).Length -gt 5MB) { Move-Item $file "$file.1" -Force }
    [IO.File]::AppendAllText($file, $line + "`r`n", (New-Object Text.UTF8Encoding $false))
  } catch { }
}

# ---------------------------------------------------------------------------------------------
# Request parser. Deterministic and strict: anything unexpected is a rejection with a reason.
# Values are only ever passed on as separate, validated arguments, never pasted into a command.

$script:PcRx = @{
  Kind   = '^(build|test|live|ask)$'
  Branch = '^[A-Za-z0-9][A-Za-z0-9._/-]{0,99}$'
  Commit = '^[0-9a-f]{40}$'
  Script = '^bench/live/[A-Za-z0-9._-]+\.ps1$'
  # Live-test arguments: words, numbers, switches and comma lists. No quotes, $ ` ; | & ( ) < > { } @ # %
  # and no slashes, so they can't escape the -Command string run.ps1 builds, or name a path.
  LiveArgs = '^[A-Za-z0-9 ,.:=_+-]{0,200}$'
  # cargo test filter: one token, a test name or module path.
  Filter = '^[A-Za-z0-9_:]{1,100}$'
  Where  = '^(vm|pc|either)$'
  Needs  = '^(none|music|phone|desktop-clear|emulator|secrets)$'
  From   = '^[A-Za-z0-9 ._,:()/#+-]{1,120}$'
  Reply  = '^[0-9]{1,6}$'
  Repo   = '^(brim-src|brim-android)$'
  # ci:<branch on brim-android>; the branch is checked like any other.
  Apk    = '^ci:(.+)$'
  Abi    = '^(arm64-v8a|x86_64)$'
  # Parameters the gateway fills in itself, and the prefixes PowerShell would bind to them, in any
  # case: -Exe (-E, -Ex), -Apk (-A, -Ap), -Adb (-Ad), -Serial (-S ... -Seria). tools/pc.sh mirrors this.
  Owned  = '(^|\s)-(e(xe?)?|a(pk?|db?)?|s(e(r(i(al?)?)?)?)?)(\b|:|$)'
}
$script:PcKeys = @('kind', 'branch', 'commit', 'script', 'args', 'where', 'needs', 'from', 'reply', 'repo', 'apk', 'abi')

function Test-PcBranchName([string]$Branch) {
  if ($Branch -cnotmatch $script:PcRx.Branch) { return $false }
  if ($Branch.Contains('..') -or $Branch.Contains('//') -or $Branch.EndsWith('/') -or $Branch.EndsWith('.') -or
      $Branch.EndsWith('.lock') -or $Branch.Contains('/.') -or $Branch.Contains('.lock/')) { return $false }
  return $true
}

# Returns @{ Ok; Error; Request (hashtable); Text (free text after the block) }.
function ConvertFrom-PcRequest([string]$Body) {
  $res = @{ Ok = $false; Error = ''; Request = $null; Text = '' }
  if ($null -eq $Body) { $Body = '' }
  $b = $Body -replace "`r`n", "`n"
  $lines = $b -split "`n"
  $open = @()
  for ($i = 0; $i -lt $lines.Count; $i++) {
    $l = $lines[$i].TrimEnd(' ', "`t")
    if ($l -ceq '```pc-request') { $open += $i }
    elseif ($l -match '^\s*(`{3,}|~{3,})\s*pc-request') { $res.Error = "line $($i + 1): a pc-request fence must be exactly ``````pc-request at the start of a line"; return $res }
  }
  if ($open.Count -eq 0) { $res.Error = 'no ```pc-request block'; return $res }
  if ($open.Count -gt 1) { $res.Error = 'more than one ```pc-request block'; return $res }
  $start = $open[0]; $end = -1
  for ($i = $start + 1; $i -lt $lines.Count; $i++) {
    if ($lines[$i].TrimEnd(' ', "`t") -ceq '```') { $end = $i; break }
  }
  if ($end -lt 0) { $res.Error = 'the ```pc-request block is not closed'; return $res }

  $req = @{}
  for ($i = $start + 1; $i -lt $end; $i++) {
    $l = $lines[$i]
    if ($l -match '^[ \t]*$') { continue }
    if ($l -match '[^\x20-\x7E\t]') { $res.Error = "line $($i + 1): only plain ASCII is allowed in the block"; return $res }
    $m = [regex]::Match($l, '^([a-z]+):[ \t]*(.*?)[ \t]*$')
    if (-not $m.Success) { $res.Error = "line $($i + 1): expected 'key: value'"; return $res }
    $k = $m.Groups[1].Value; $v = $m.Groups[2].Value
    if ($script:PcKeys -cnotcontains $k) { $res.Error = "unknown key '$k'"; return $res }
    if ($req.ContainsKey($k)) { $res.Error = "key '$k' given twice"; return $res }
    $req[$k] = $v
  }
  $err = Test-PcRequestFields $req
  if ($err) { $res.Error = $err; return $res }
  $res.Ok = $true
  $res.Request = $req
  if ($end + 1 -lt $lines.Count) { $res.Text = ($lines[($end + 1)..($lines.Count - 1)] -join "`n").Trim() }
  return $res
}

# Validates (and fills defaults into) a request hashtable. Returns '' or the reason it is invalid.
# job.ps1 calls it again on what the poller hands over, and on sub-jobs an ask agent asks for.
function Test-PcRequestFields([hashtable]$req) {
  foreach ($k in @($req.Keys)) {
    if ($script:PcKeys -cnotcontains $k) { return "unknown key '$k'" }
    if ($null -eq $req[$k]) { $req[$k] = '' }
    if ($req[$k] -isnot [string]) { return "key '$k' must be text" }
    if ($req[$k] -match '[^\x20-\x7E]') { return "key '$k' has characters outside plain ASCII" }
  }
  foreach ($k in @('kind', 'branch', 'commit', 'from')) {
    if (-not $req.ContainsKey($k) -or $req[$k] -eq '') { return "missing '$k'" }
  }
  if ($req.kind -cnotmatch $script:PcRx.Kind) { return 'kind must be build, test, live or ask' }
  if (-not (Test-PcBranchName $req.branch)) { return 'branch is not a valid branch name' }
  if ($req.commit -cnotmatch $script:PcRx.Commit) { return 'commit must be a full 40-character lower-case hex sha' }
  if ($req.from -cnotmatch $script:PcRx.From) { return 'from has characters outside letters, digits, spaces and ._,:()/#+-' }
  if ($req.ContainsKey('reply') -and $req.reply -ne '' -and $req.reply -cnotmatch $script:PcRx.Reply) { return 'reply must be an issue number' }

  foreach ($k in @('script', 'args', 'where', 'needs', 'reply', 'repo', 'apk', 'abi')) { if (-not $req.ContainsKey($k)) { $req[$k] = '' } }
  if ($req.needs -eq '') { $req.needs = 'none' }
  if ($req.needs -cnotmatch $script:PcRx.Needs) { return 'needs must be none, music, phone, desktop-clear, emulator or secrets' }
  if ($req.repo -eq '') { $req.repo = 'brim-src' }
  if ($req.repo -cnotmatch $script:PcRx.Repo) { return 'repo must be brim-src or brim-android' }
  # brim-android: one fixed command (gradlew testDebugUnitTest), nothing the requester can steer.
  if ($req.repo -eq 'brim-android') {
    if ($req.kind -ne 'test') { return 'repo brim-android only takes kind: test (the gateway runs gradlew testDebugUnitTest)' }
    if ($req.args -ne '') { return 'args is not taken with repo brim-android: the gateway always runs gradlew testDebugUnitTest' }
  }
  if ($req.kind -ne 'live' -and ($req.apk -ne '' -or $req.abi -ne '')) { return 'apk and abi are only for kind: live' }
  if ($req.kind -eq 'live') {
    if ($req.script -cnotmatch $script:PcRx.Script -or $req.script.Contains('..')) { return 'script must be bench/live/<name>.ps1' }
    if ($req.args -cnotmatch $script:PcRx.LiveArgs) { return 'args may only hold letters, digits, spaces and ,.:=_+- (200 at most)' }
    if ($req.args -match $script:PcRx.Owned) { return 'leave -Exe, -Apk, -Adb and -Serial (and their prefixes -E, -Ex, -A, -Ap, -Ad, -S ...) out of args; the gateway passes those itself' }
    # A value with no -Name before it would bind by position, possibly to -Exe, -Apk, -Adb or -Serial.
    # job.ps1 checks every value against the script's own parameters too.
    if ($req.args -ne '' -and $req.args -notmatch '^-[A-Za-z]') { return 'args must start with a -Name: values are only passed by name, never by position' }
    if ($req.where -eq '') { $req.where = 'vm' }
    if ($req.where -cnotmatch $script:PcRx.Where) { return 'where must be vm, pc or either' }
    # Anything the VM can't give means Mehdi's PC: music, the phone, a clear desktop, and the NAS
    # emulator (vm-run.ps1 pauses it during VM runs, and adb runs from the PC).
    if ($req.needs -ne 'none' -and $req.needs -ne 'secrets') { $req.where = 'pc' }
    if ($req.apk -ne '') {
      $m = [regex]::Match($req.apk, $script:PcRx.Apk)
      if (-not $m.Success -or -not (Test-PcBranchName $m.Groups[1].Value)) { return 'apk must be ci:<branch on brim-android>' }
      if (@('phone', 'emulator') -notcontains $req.needs) { return 'an apk is installed over adb, so it needs needs: phone or needs: emulator' }
      # The emulator is x86_64: arm64 builds with native code crash under its ARM translation.
      if ($req.abi -eq '') { $req.abi = $(if ($req.needs -eq 'emulator') { 'x86_64' } else { 'arm64-v8a' }) }
      if ($req.abi -cnotmatch $script:PcRx.Abi) { return 'abi must be arm64-v8a or x86_64' }
    } elseif ($req.abi -ne '') { return 'abi is only for an apk' }
  } else {
    if ($req.script -ne '') { return "script is only for kind: live" }
    if ($req.where -ne '') { return "where is only for kind: live" }
    if ($req.needs -ne 'none' -and $req.needs -ne 'secrets') { return "needs other than none or secrets is only for kind: live" }
    if ($req.kind -eq 'test') {
      if ($req.args -ne '' -and $req.args -cnotmatch $script:PcRx.Filter) { return 'args for test is one cargo test filter: letters, digits, _ and ::' }
    } elseif ($req.args -ne '') { return "args is only for kind: live or test" }
  }
  return ''
}

# Parses live-test args the way run.ps1 will, and refuses anything but parameters, plain words,
# numbers and the , and .. operators. The charset check already rules out the rest; this is the
# second lock on the same door.
function Test-PcLiveArgTokens([string]$ArgText) {
  if (-not $ArgText) { return '' }
  $errs = $null
  $tokens = [System.Management.Automation.PSParser]::Tokenize("& x $ArgText", [ref]$errs)
  if ($errs -and $errs.Count) { return 'args do not parse' }
  $ok = @('Operator', 'Command', 'CommandParameter', 'CommandArgument', 'Number', 'NewLine', 'StatementSeparator')
  $i = 0
  foreach ($t in $tokens) {
    $i++
    if ($i -le 2) { continue }
    if ($ok -notcontains "$($t.Type)") { return "args hold a $($t.Type) token" }
    if ("$($t.Type)" -eq 'Operator' -and @(',', '..') -notcontains $t.Content) { return "args hold the operator $($t.Content)" }
    if ("$($t.Type)" -eq 'Command' -or "$($t.Type)" -eq 'StatementSeparator' -or "$($t.Type)" -eq 'NewLine') { return 'args hold a second command' }
  }
  return ''
}

# Checks live args against the script's declared parameters ($Params: @{ Name; Switch } each, from
# Get-PcScriptInfo): every value must follow a -Name that takes one, or continue a , list. A value
# with no name would bind by position, and a script's parameters are positional by default, so
# `x.exe y.apk 1.2.3.4:5555` would land in -Adb, -Apk and -Serial. Returns '' or why not.
function Test-PcLiveArgBinding([string]$ArgText, $Params) {
  if (-not $ArgText) { return '' }
  $errs = $null
  $tokens = @([System.Management.Automation.PSParser]::Tokenize("& x $ArgText", [ref]$errs))
  if ($errs -and $errs.Count) { return 'args do not parse' }
  $owned = @('Exe', 'Apk', 'Adb', 'Serial')
  $want = $false; $cont = $false; $hadValue = $false
  for ($i = 2; $i -lt $tokens.Count; $i++) {
    $t = $tokens[$i]; $type = "$($t.Type)"
    if ($type -eq 'CommandParameter') {
      $name = $t.Content.TrimStart('-')
      $colon = $name.EndsWith(':')
      $name = $name.TrimEnd(':')
      $hits = @(@($Params) | Where-Object { $_.Name -ieq $name })
      if ($hits.Count -eq 0) { $hits = @(@($Params) | Where-Object { $_.Name.StartsWith($name, [StringComparison]::OrdinalIgnoreCase) }) }
      if ($hits.Count -eq 0) { return "the script has no parameter -$name" }
      if ($hits.Count -gt 1) { return "-$name could be any of -$(($hits | ForEach-Object { $_.Name }) -join ', -')" }
      if ($owned -contains $hits[0].Name) { return "-$name is -$($hits[0].Name), which the gateway passes itself" }
      $want = ($colon -or -not $hits[0].Switch); $cont = $false; $hadValue = $false
    } elseif ($type -eq 'CommandArgument' -or $type -eq 'Number') {
      if ($want -or $cont) { $want = $false; $cont = $false; $hadValue = $true }
      else { return "'$($t.Content)' has no -Name before it, so it would bind by position" }
    } elseif ($type -eq 'Operator' -and @(',', '..') -contains $t.Content) {
      if (-not $hadValue) { return "args have a $($t.Content) with no value before it" }
      $cont = $true; $hadValue = $false
    } else { return "args hold a $type token" }
  }
  return ''
}

# Which open issues are ours to look at. $Issue: @{ number; state; labels = string[]; body; labelTrusted }.
# Returns @{ Action = 'skip' | 'consider'; Reason }. Skips are silent (never comment on a public
# feedback issue). labelTrusted: the pc-request label was last added by a collaborator with write access.
function Test-PcIssueGate($Issue) {
  $labels = @($Issue.labels)
  if ($Issue.state -and $Issue.state -ne 'OPEN' -and $Issue.state -ne 'open') { return @{ Action = 'skip'; Reason = 'not open' } }
  if ($labels -notcontains 'pc-request') { return @{ Action = 'skip'; Reason = 'no pc-request label' } }
  if ($labels -contains 'feedback') { return @{ Action = 'skip'; Reason = 'has the feedback label' } }
  foreach ($s in $script:PcCfg.StateLabels) { if ($labels -contains $s) { return @{ Action = 'skip'; Reason = "already $s" } } }
  if ("$($Issue.body)".Contains($script:PcCfg.FeedbackMark)) { return @{ Action = 'skip'; Reason = 'body came from the feedback box' } }
  if ($Issue.labelTrusted -ne $true) { return @{ Action = 'skip'; Reason = 'pc-request was not added by a collaborator with write access' } }
  return @{ Action = 'consider'; Reason = '' }
}

# ---------------------------------------------------------------------------------------------
# Gates: kill switch, rate limits, VM reachability and the PC gate. Pure: everything it needs is
# passed in, so -SelfTest can feed it any clock or state.
#   $State: @{ Now; Paused; IdleMinutes; GateText; Counts; VmReachable (bool or scriptblock); ForcePc;
#              Locked (the workstation is locked); AskHoldUntil (datetime or $null);
#              Issue (number); PhoneNamed, PcNamed (the @{ Number; Hash } lines of phone-gate.txt and
#              pc-gate.txt); AdbPhone (the phone's adb serial or '', or a scriptblock);
#              EmulatorReady (bool or scriptblock) }
# Returns @{ Action = 'run' | 'wait' | 'needs-mehdi' | 'paused'; Where; Reason; Key; Opened }.
# Opened says what let a needs-Mehdi job run: 'force' (-RunNeedsMehdi), 'phone-gate' or 'pc-gate'
# (the gate file named it, with the request's hash; the line is used up when the job starts), or ''.

# A locked workstation shuts the gate even when the gate file says open: UI tests and screenshots
# can't work against the lock screen. The file may also name issues (below); only a line that is
# exactly `open` opens the gate for every where: pc job.
function Test-PcPcGate($State) {
  if ($State.ForcePc) { return $true }
  if ($State.Locked) { return $false }
  foreach ($l in ("$($State.GateText)" -split "`r?`n")) { if ($l.Trim() -eq 'open') { return $true } }
  return ($State.IdleMinutes -ge $script:PcCfg.IdleMinutes)
}

# A gate file line: `97 3fa2c1d07e` (the issue and its request's hash, as its note gives them), or
# `97` / `#97` with no hash, which names the issue but opens nothing (see Test-PcGateNamed).
$script:PcGateLineRx = '^\s*#?([0-9]{1,6})(?:\s+([0-9a-fA-F]{6,64}))?\s*$'

# The @{ Number; Hash } lines of a gate file. Anything else on a line is ignored.
function Get-PcGateEntries([string]$Text) {
  foreach ($l in ("$Text" -split "`r?`n")) {
    $m = [regex]::Match($l, $script:PcGateLineRx)
    if ($m.Success) { @{ Number = [int]$m.Groups[1].Value; Hash = $m.Groups[2].Value.ToLowerInvariant() } }
  }
}

# The issue numbers a gate file names, hash or not.
function Get-PcGateIssues([string]$Text) { foreach ($e in @(Get-PcGateEntries $Text)) { $e.Number } }

# What Mehdi approves by naming an issue: the parsed request, every key, so a different script,
# args, commit or apk is a different hash. 10 hex characters of SHA-256.
function Get-PcRequestHash([hashtable]$Req) {
  $text = (@($script:PcKeys | ForEach-Object { "$_=$($Req[$_])" }) -join "`n")
  $sha = [Security.Cryptography.SHA256]::Create()
  try { $h = $sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($text)) } finally { $sha.Dispose() }
  return (-join ($h[0..4] | ForEach-Object { $_.ToString('x2') }))
}

# Does a gate file's lines name issue $Issue for the request with hash $Hash? 'ok', 'stale' (named,
# but without that hash: the request changed since the note Mehdi read, or the line has no hash)
# or '' (not named).
function Test-PcGateNamed($Entries, [int]$Issue, [string]$Hash) {
  $mine = @(@($Entries) | Where-Object { $_ -and [int]$_.Number -eq $Issue })
  if ($mine.Count -eq 0) { return '' }
  if (@($mine | Where-Object { "$($_.Hash)" -eq $Hash }).Count) { return 'ok' }
  return 'stale'
}

# The gate file's text without the lines naming issue $Number (other lines are kept as they are).
function Remove-PcGateIssueText([string]$Text, [int]$Number) {
  $keep = @(("$Text" -split "`r?`n") | Where-Object {
    $m = [regex]::Match($_, $script:PcGateLineRx)
    -not ($m.Success -and [int]$m.Groups[1].Value -eq $Number)
  })
  return (($keep -join "`r`n").Trim())
}

# Get-Content reads a BOM (an `echo 97 > phone-gate.txt` from Windows PowerShell writes UTF-16).
function Read-PcGateFile([string]$Name) {
  $f = Get-PcPath $Name
  if (Test-Path $f) { return "$(Get-Content $f -Raw)" }
  return ''
}

# Takes issue $Number's lines out of a gate file and returns them (to put back if the job is
# queued again). The file is deleted once nothing is left in it.
function Remove-PcGateLine([string]$Name, [int]$Number) {
  $f = Get-PcPath $Name
  if (-not (Test-Path $f)) { return @() }
  $text = "$(Get-Content $f -Raw)"
  $gone = @(("$text" -split "`r?`n") | Where-Object {
    $m = [regex]::Match($_, $script:PcGateLineRx)
    $m.Success -and [int]$m.Groups[1].Value -eq $Number
  } | ForEach-Object { $_.Trim() })
  if ($gone.Count -eq 0) { return @() }
  $rest = Remove-PcGateIssueText $text $Number
  if ($rest) { Set-Content $f $rest -Encoding ASCII } else { Remove-Item $f -Force }
  return $gone
}

# Puts lines taken by Remove-PcGateLine back (a job that was queued again before it ran).
function Add-PcGateLines([string]$Name, [string[]]$Lines) {
  $Lines = @($Lines | Where-Object { $_ -and $_ -match $script:PcGateLineRx })
  if ($Lines.Count -eq 0) { return }
  $f = Get-PcPath $Name
  $text = (Read-PcGateFile $Name).Trim()
  if ($text) { $text += "`r`n" }
  New-Item -ItemType Directory (Split-Path $f) -Force | Out-Null
  Set-Content $f ($text + ($Lines -join "`r`n")) -Encoding ASCII
}

# Uses up every line naming issue $Number in both gate files, whatever let its job start: a line
# left behind would approve the issue again if it were reopened. Returns @{ <file> = lines }.
function Remove-PcGateLines([int]$Number) {
  $taken = @{}
  foreach ($name in @('phone-gate.txt', 'pc-gate.txt')) {
    $l = @(Remove-PcGateLine $name $Number)
    if ($l.Count) { $taken[$name] = $l }
  }
  return $taken
}

# The live PC state the gate needs, read now.
function Get-PcPcGateState {
  @{ GateText = (Get-PcGateText); IdleMinutes = (Get-PcIdleMinutes); Locked = (Test-PcLocked) }
}

function Get-PcCounts($Counts, [datetime]$Now) {
  $today = $Now.ToString('yyyy-MM-dd')
  if ($null -eq $Counts -or "$($Counts.date)" -ne $today) { return @{ date = $today; total = 0; ask = 0 } }
  return @{ date = $today; total = [int]$Counts.total; ask = [int]$Counts.ask }
}

function Test-PcRate($Counts, [string]$Kind, [datetime]$Now) {
  $c = Get-PcCounts $Counts $Now
  if ($c.total -ge $script:PcCfg.JobsPerDay) { return "the daily limit of $($script:PcCfg.JobsPerDay) jobs is used up; it runs tomorrow" }
  if ($Kind -eq 'ask' -and $c.ask -ge $script:PcCfg.AsksPerDay) { return "the daily limit of $($script:PcCfg.AsksPerDay) ask jobs is used up; it runs tomorrow" }
  return ''
}

function New-PcDecision([string]$Action, [string]$Where = '', [string]$Reason = '', [string]$Key = '', [string]$Opened = '') {
  @{ Action = $Action; Where = $Where; Reason = $Reason; Key = $Key; Opened = $Opened }
}

function Get-PcGateDecision([hashtable]$Request, $State) {
  if ($State.Paused) { return (New-PcDecision 'paused' '' 'the gateway is paused' 'paused') }
  $needs = "$($Request.needs)"
  # Signing and release keys never go near the gateway: no gate, not even -RunNeedsMehdi, opens it.
  if ($needs -eq 'secrets') { return (New-PcDecision 'needs-mehdi' '' 'it needs secrets (a signing or release key), which the gateway never handles' 'secrets') }
  $opened = ''
  if ($State.ForcePc) { $opened = 'force' }
  if (@('phone', 'music', 'desktop-clear') -contains $needs) {
    if (-not $opened) {
      # Mehdi's line names the request his note described (its hash), not just the issue number.
      $hash = Get-PcRequestHash $Request
      $key = "needs-$hash"
      $stale = "is named there, but not as ``$([int]$State.Issue) $hash``: the request changed since the note Mehdi read, or the line has no hash"
      if ($needs -eq 'phone') {
        $named = Test-PcGateNamed $State.PhoneNamed ([int]$State.Issue) $hash
        if ($named -eq 'stale') { return (New-PcDecision 'needs-mehdi' 'pc' "it needs Mehdi's phone; phone-gate.txt $stale" $key) }
        if ($named -ne 'ok') { return (New-PcDecision 'needs-mehdi' 'pc' "it needs Mehdi's phone, so it waits until phone-gate.txt names it" $key) }
        $opened = 'phone-gate'
      } else {
        $named = Test-PcGateNamed $State.PcNamed ([int]$State.Issue) $hash
        if ($named -eq 'stale') { return (New-PcDecision 'needs-mehdi' 'pc' "it needs $needs; pc-gate.txt $stale" $key) }
        if ($named -ne 'ok') { return (New-PcDecision 'needs-mehdi' 'pc' "it needs $needs, so it waits until Mehdi names it in pc-gate.txt" $key) }
        if ($State.Locked) { return (New-PcDecision 'wait' 'pc' 'pc-gate.txt names it, but the PC is locked, and live tests need an unlocked desktop' 'pc-locked') }
        $opened = 'pc-gate'
      }
    }
    if ($needs -eq 'phone') {
      $phone = $State.AdbPhone
      if ($phone -is [scriptblock]) { $phone = & $phone }
      if (-not $phone) { return (New-PcDecision 'wait' 'pc' 'adb devices shows no phone (or more than one); connect it over wireless adb' 'phone-device') }
    }
  }
  $rate = Test-PcRate $State.Counts $Request.kind $State.Now
  if ($rate) { return (New-PcDecision 'wait' '' $rate ('rate-' + $State.Now.ToString('yyyyMMdd'))) }
  if ($Request.kind -eq 'ask' -and $State.AskHoldUntil -and $State.Now -lt [datetime]$State.AskHoldUntil) {
    return (New-PcDecision 'wait' '' "the PC's Claude hit a usage or rate limit; asks wait until $(([datetime]$State.AskHoldUntil).ToString('HH:mm'))" 'ask-hold')
  }
  if ($Request.kind -ne 'live') { return (New-PcDecision 'run' 'pc' '' '' $opened) }

  if ($needs -eq 'emulator') {
    $emu = $State.EmulatorReady
    if ($emu -is [scriptblock]) { $emu = & $emu }
    if (-not $emu) { return (New-PcDecision 'wait' 'pc' "the NAS Android emulator ($($script:PcCfg.EmuSerial)) isn't up" 'emulator') }
  }
  # Mehdi's word (his -RunNeedsMehdi, or his line in a gate file) stands in for the idle rule.
  if ($opened) { return (New-PcDecision 'run' 'pc' '' '' $opened) }
  $where = $Request.where
  if ($where -eq 'vm' -or $where -eq 'either') {
    $up = $State.VmReachable
    if ($up -is [scriptblock]) { $up = & $up }
    if ($up) { return (New-PcDecision 'run' 'vm') }
    if ($where -eq 'vm') { return (New-PcDecision 'wait' 'vm' "the NAS test VM ($($script:PcCfg.Vm)) can't be reached" 'vm') }
  }
  if (Test-PcPcGate $State) { return (New-PcDecision 'run' 'pc') }
  $why = "Mehdi is using the PC (idle under $($script:PcCfg.IdleMinutes) min and no open gate file)"
  $key = 'pc'
  if ($State.Locked) { $why = 'the PC is locked, and live tests need an unlocked desktop'; $key = 'pc-locked' }
  if ($where -eq 'either') { $why = "the VM can't be reached and $why" }
  return (New-PcDecision 'wait' 'pc' $why $key)
}

function Read-PcCounts {
  $f = Join-Path (Get-PcPath 'state') 'counts.json'
  if (-not (Test-Path $f)) { return $null }
  try { return (Get-Content $f -Raw | ConvertFrom-Json) } catch { return $null }
}

# Until when ask jobs wait after a usage limit, or $null.
function Get-PcAskHold {
  $f = Join-Path (Get-PcPath 'state') 'ask-hold.txt'
  if (-not (Test-Path $f)) { return $null }
  try { return [datetime]::Parse((Get-Content $f -Raw).Trim(), [Globalization.CultureInfo]::InvariantCulture) } catch { return $null }
}

function Set-PcAskHold([int]$Minutes) {
  $dir = Get-PcPath 'state'
  if (-not (Test-Path $dir)) { New-Item -ItemType Directory $dir -Force | Out-Null }
  (Get-Date).AddMinutes($Minutes).ToString('o') | Set-Content (Join-Path $dir 'ask-hold.txt') -Encoding ASCII
}

# Did the ask agent stop because of a Claude usage limit, rate limit or overload (clears by itself)?
# $Info: the parsed `claude -p --output-format json` result.
function Test-PcAskRetryable($Info) {
  if (-not $Info -or -not $Info.is_error) { return $false }
  $code = "$($Info.api_error_status)"
  if ($code -eq '429' -or $code -eq '529') { return $true }
  return ("$($Info.result)" -match 'usage limit|rate limit|rate_limit|overloaded|\b429\b|\b529\b')
}

function Add-PcCount([string]$Kind, [int]$Delta = 1) {
  $c = Get-PcCounts (Read-PcCounts) (Get-Date)
  $c.total = [Math]::Max(0, $c.total + $Delta)
  if ($Kind -eq 'ask') { $c.ask = [Math]::Max(0, $c.ask + $Delta) }
  $dir = Get-PcPath 'state'
  if (-not (Test-Path $dir)) { New-Item -ItemType Directory $dir -Force | Out-Null }
  ($c | ConvertTo-Json) | Set-Content (Join-Path $dir 'counts.json') -Encoding ASCII
}

function Get-PcGateText {
  $f = Get-PcPath 'pc-gate.txt'
  if (Test-Path $f) { return (Get-Content $f -Raw) }
  return ''
}

function Test-PcPaused { Test-Path (Get-PcPath 'paused.txt') }

# ---------------------------------------------------------------------------------------------
# Scrubber. Every text that leaves the PC goes through it: drop whole lines that look like a secret
# or private setting, and lines holding any exact secret value read at start.

$script:PcScrubPatterns = @(
  'mod\.calendar\.url', 'mod\.weather\.', 'mod\.dock\.items', 'webcal:', '\.ics\b',
  'https?://[^ ]*(token|key|secret|sig)=', 'ghp_', 'gho_', 'ghu_', 'ghs_', 'github_pat_', '-----BEGIN', 'password',
  'sk-ant-', 'CLAUDE_CODE_OAUTH_TOKEN', 'ANTHROPIC_API_KEY'
)

function Invoke-PcScrub([string]$Text, [string[]]$Secrets = @()) {
  if ([string]::IsNullOrEmpty($Text)) { return $Text }
  $out = New-Object Text.StringBuilder
  $lines = ($Text -replace "`r`n", "`n") -split "`n"
  $first = $true
  foreach ($l in $lines) {
    $drop = $false
    foreach ($p in $script:PcScrubPatterns) { if ($l -match $p) { $drop = $true; break } }
    if (-not $drop -and $Secrets) {
      foreach ($s in $Secrets) { if ($s -and $l.IndexOf($s, [StringComparison]::OrdinalIgnoreCase) -ge 0) { $drop = $true; break } }
    }
    if ($drop) { $l = '[line removed by the gateway scrubber]' }
    if (-not $first) { [void]$out.Append("`n") }
    [void]$out.Append($l)
    $first = $false
  }
  return $out.ToString()
}

function Limit-PcText([string]$Text, [int]$Max = 60000) {
  if ($null -eq $Text -or $Text.Length -le $Max) { return $Text }
  $note = "`n`n[... cut by the gateway: $($Text.Length - $Max + 80) more characters ...]"
  return $Text.Substring(0, $Max - $note.Length) + $note
}

# The exact values to scrub: the lines of every text file under ~\.secrets and the private keys in
# ~\.ssh, the private settings' values, and the token the ask agent runs with. Kept in memory only.
function Get-PcSecretValues {
  $vals = New-Object Collections.Generic.List[string]
  # Names that sit in secret files next to the secrets but appear everywhere else too; scrubbing on
  # them would blank half of every comment.
  $common = @('mehdiacho', 'mehdiacho@gmail.com', 'brim-src', 'brimvm', 'nassync', 'brim', 'github.com')
  $add = {
    param($v, [int]$min = 12)
    $v = "$v".Trim()
    if ($v.Length -ge $min -and $common -notcontains $v) { $vals.Add($v) }
  }
  $files = @()
  foreach ($d in @("$HOME\.secrets", "$HOME\.ssh")) {
    if (Test-Path $d) {
      $files += Get-ChildItem $d -Recurse -File -ErrorAction SilentlyContinue |
        Where-Object { $_.Length -lt 256KB -and $_.Extension -ne '.pub' -and $_.Name -ne 'known_hosts' -and $_.Name -ne 'config' -and $_.Name -notlike 'known_hosts*' }
    }
  }
  foreach ($f in $files) {
    try {
      $bytes = [IO.File]::ReadAllBytes($f.FullName)
      if ($bytes -contains 0) { continue }
      foreach ($line in ([Text.Encoding]::UTF8.GetString($bytes) -split "`r?`n")) {
        # Single words like "true" or a path are not secrets, and dropping every line with them would gut logs.
        if ($line.Trim() -notmatch '\s' -or $line.Trim().Length -ge 24) { & $add $line }
        $kv = [regex]::Match($line, '^\s*[A-Za-z0-9_.-]+\s*[=:]\s*(.+)$')
        if ($kv.Success) { & $add $kv.Groups[1].Value.Trim('"', "'", ' ') }
      }
    } catch { }
  }
  foreach ($f in @("$env:LOCALAPPDATA\Brim\settings.txt", $script:PcCfg.Baseline)) {
    if (-not (Test-Path $f)) { continue }
    try {
      foreach ($line in (Get-Content $f -ErrorAction Stop)) {
        $kv = [regex]::Match($line, '^(mod\.calendar\.url|mod\.weather\.[^=]*|mod\.dock\.items)\s*=\s*(.+)$')
        if ($kv.Success) {
          & $add $kv.Groups[2].Value 8
          foreach ($part in ($kv.Groups[2].Value -split '[|;,]')) { & $add $part 8 }
        }
      }
    } catch { }
  }
  return ,$vals.ToArray()
}

# ---------------------------------------------------------------------------------------------
# Native helpers: a process runner that never blocks on a grandchild holding the pipes (a live test
# leaves brim.exe running), kills the whole tree on timeout, and reads UTF-8; idle time; PE imports.

if (-not ('PcRunner' -as [type])) {
  Add-Type -TypeDefinition @'
using System;
using System.Collections;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
public class PcRunResult { public int ExitCode; public bool TimedOut; public string StdOut; public string StdErr; }
public static class PcRunner {
  [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public uint cbSize; public uint dwTime; }
  [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO plii);
  [DllImport("kernel32.dll")] static extern uint GetTickCount();
  public static double IdleMinutes() {
    LASTINPUTINFO i = new LASTINPUTINFO(); i.cbSize = (uint)Marshal.SizeOf(i);
    if (!GetLastInputInfo(ref i)) return 0;
    return (double)unchecked(GetTickCount() - i.dwTime) / 60000.0;
  }
  [DllImport("user32.dll", SetLastError = true)] static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
  [DllImport("user32.dll", SetLastError = true)] static extern bool SwitchDesktop(IntPtr desk);
  [DllImport("user32.dll", SetLastError = true)] static extern bool CloseDesktop(IntPtr desk);
  // The input desktop is the secure (Winlogon) desktop while the workstation is locked: then it
  // can't be opened, or switching to it fails.
  public static bool IsLocked() {
    IntPtr d = OpenInputDesktop(0, false, 0x0100);
    if (d == IntPtr.Zero) return true;
    bool ok = SwitchDesktop(d);
    CloseDesktop(d);
    return !ok;
  }
  public static void KillTree(int pid) {
    ProcessStartInfo k = new ProcessStartInfo("taskkill.exe", "/PID " + pid + " /T /F");
    k.UseShellExecute = false; k.CreateNoWindow = true; k.RedirectStandardOutput = true; k.RedirectStandardError = true;
    try { Process p = Process.Start(k); p.WaitForExit(30000); } catch { }
  }
  public static PcRunResult Run(string file, string args, string cwd, IDictionary env, string[] unset, string stdin, int timeoutMs) {
    ProcessStartInfo psi = new ProcessStartInfo(file, args);
    psi.WorkingDirectory = cwd; psi.UseShellExecute = false; psi.CreateNoWindow = true;
    psi.RedirectStandardOutput = true; psi.RedirectStandardError = true; psi.RedirectStandardInput = stdin != null;
    psi.StandardOutputEncoding = new UTF8Encoding(false); psi.StandardErrorEncoding = new UTF8Encoding(false);
    if (unset != null) foreach (string u in unset) { if (psi.EnvironmentVariables.ContainsKey(u)) psi.EnvironmentVariables.Remove(u); }
    if (env != null) foreach (DictionaryEntry e in env) psi.EnvironmentVariables[(string)e.Key] = (string)e.Value;
    StringBuilder o = new StringBuilder(); StringBuilder er = new StringBuilder(); int cap = 8 * 1024 * 1024;
    Process p = new Process(); p.StartInfo = psi;
    p.OutputDataReceived += (s, a) => { if (a.Data != null) lock (o) { if (o.Length < cap) o.AppendLine(a.Data); } };
    p.ErrorDataReceived += (s, a) => { if (a.Data != null) lock (er) { if (er.Length < cap) er.AppendLine(a.Data); } };
    p.Start(); p.BeginOutputReadLine(); p.BeginErrorReadLine();
    if (stdin != null) {
      byte[] b = new UTF8Encoding(false).GetBytes(stdin);
      p.StandardInput.BaseStream.Write(b, 0, b.Length); p.StandardInput.BaseStream.Flush(); p.StandardInput.Close();
    }
    PcRunResult r = new PcRunResult();
    if (!p.WaitForExit(timeoutMs)) { r.TimedOut = true; KillTree(p.Id); p.WaitForExit(30000); }
    System.Threading.Thread.Sleep(700);
    r.ExitCode = p.HasExited ? p.ExitCode : -1;
    lock (o) { r.StdOut = o.ToString(); }
    lock (er) { r.StdErr = er.ToString(); }
    return r;
  }
}
'@
}

# Quotes one argument for CommandLineToArgvW, so a value always arrives as exactly one argument.
function ConvertTo-PcArg([string]$a) {
  if ($null -eq $a -or $a -eq '') { return '""' }
  if ($a -notmatch '[\s"]') { return $a }
  $sb = New-Object Text.StringBuilder
  [void]$sb.Append('"')
  $bs = 0
  foreach ($c in $a.ToCharArray()) {
    if ($c -eq [char]'\') { $bs++; continue }
    if ($c -eq [char]'"') { [void]$sb.Append(('\' * ($bs * 2 + 1)) + '"'); $bs = 0; continue }
    [void]$sb.Append(('\' * $bs) + $c); $bs = 0
  }
  [void]$sb.Append(('\' * ($bs * 2)) + '"')
  return $sb.ToString()
}

function Invoke-PcProcess {
  param(
    [Parameter(Mandatory)][string]$File,
    [string[]]$ArgumentList = @(),
    [string]$WorkingDirectory = '',
    [double]$TimeoutMinutes = 30,
    [hashtable]$Environment = @{},
    [string[]]$Unset = @(),
    [AllowNull()][string]$StdinText = $null,
    [string]$LogPath = ''
  )
  if (-not $WorkingDirectory) { $WorkingDirectory = (Get-Location).ProviderPath }
  $argLine = (@($ArgumentList) | ForEach-Object { ConvertTo-PcArg $_ }) -join ' '
  $envMap = New-Object Collections.Hashtable
  foreach ($k in $Environment.Keys) { $envMap[$k] = [string]$Environment[$k] }
  $stdin = $null
  if ($PSBoundParameters.ContainsKey('StdinText')) { $stdin = $StdinText }
  $r = [PcRunner]::Run($File, $argLine, $WorkingDirectory, $envMap, $Unset, $stdin, [int]($TimeoutMinutes * 60000))
  if ($LogPath) {
    $text = "== $(Split-Path $File -Leaf) (exit $($r.ExitCode)$(if ($r.TimedOut) { ', timed out' }))`r`n== stdout`r`n$($r.StdOut)`r`n== stderr`r`n$($r.StdErr)`r`n"
    [IO.File]::AppendAllText($LogPath, $text, (New-Object Text.UTF8Encoding $false))
  }
  return $r
}

function Get-PcIdleMinutes { [PcRunner]::IdleMinutes() }

function Test-PcLocked { try { return [PcRunner]::IsLocked() } catch { return $false } }

# ---------------------------------------------------------------------------------------------
# Mehdi's settings.txt around a PC live run. The backup in state\ is his real settings; it is only
# ever written from settings.txt when no backup exists, so a run that was killed part way (its
# finally never ran) can't have its test settings copied over the real ones by the next run.

# Before a PC live run: if a backup is left over, put it back first and keep it; else make one.
function Save-PcSettingsBackup([string]$Settings, [string]$Backup) {
  if (Test-Path $Backup) {
    Copy-Item $Backup $Settings -Force
    return 'restored-stale'
  }
  if (Test-Path $Settings) {
    New-Item -ItemType Directory (Split-Path $Backup) -Force | Out-Null
    Copy-Item $Settings $Backup -Force
    return 'saved'
  }
  return 'none'
}

# After a PC live run: put the backup back over settings.txt and remove it.
function Restore-PcSettingsBackup([string]$Settings, [string]$Backup) {
  if (-not (Test-Path $Backup)) { return $false }
  $same = (Test-Path $Settings) -and ((Get-FileHash $Settings).Hash -eq (Get-FileHash $Backup).Hash)
  if (-not $same) { Copy-Item $Backup $Settings -Force }
  Remove-Item $Backup -Force -ErrorAction SilentlyContinue
  return $true
}

function Get-PcLivePaths {
  @{ Settings = "$env:LOCALAPPDATA\Brim\settings.txt"; Backup = (Join-Path (Get-PcPath 'state') 'settings.backup'); Owner = "$env:LOCALAPPDATA\Brim\live-test.owner" }
}

# Starts Mehdi's own Brim again through the installed restore-brim.ps1, with none of the gateway's
# secrets in its environment.
function Start-PcMehdiBrim {
  $restore = Join-Path $PSScriptRoot 'restore-brim.ps1'
  if (-not (Test-Path $restore)) { Write-PcLog "restore-brim.ps1 is not installed; Mehdi's Brim was not restarted"; return }
  $ps = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
  Invoke-PcProcess -File $ps -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $restore) -TimeoutMinutes $script:PcCfg.Timeouts.restore `
    -Environment @{ BRIM_LIVE_HELD = '1' } -Unset $script:PcCfg.ChildUnset | Out-Null
}

# A gateway PC live run was killed (job timeout, task limit, reboot) before its finally ran: the
# backup is still there. Take the live-test lock (a dead holder leaves it abandoned, which counts
# as taken), stop the test's Brim, put Mehdi's settings back, restart his Brim, drop the owner file.
# Returns $true when it restored something. If a live run is still going (lock held), leaves it.
function Invoke-PcRestoreAfterCrash {
  $p = Get-PcLivePaths
  if (-not (Test-Path $p.Backup)) { return $false }
  $m = New-Object System.Threading.Mutex($false, 'Global\BrimLiveTest')
  $held = $false
  try { $held = $m.WaitOne([TimeSpan]::FromMinutes(1)) } catch [System.Threading.AbandonedMutexException] { $held = $true }
  if (-not $held) { $m.Dispose(); Write-PcLog 'a settings backup is left over, but a live test holds the lock; restoring later'; return $false }
  try {
    Write-PcLog "a PC live run was stopped part way; putting Mehdi's settings.txt back and restarting his Brim"
    Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 500
    Restore-PcSettingsBackup $p.Settings $p.Backup | Out-Null
    Start-PcMehdiBrim
    if ((Test-Path $p.Owner) -and ("$(Get-Content $p.Owner -Raw -ErrorAction SilentlyContinue)" -like 'pc-gateway*')) { Remove-Item $p.Owner -ErrorAction SilentlyContinue }
  } finally { $m.ReleaseMutex(); $m.Dispose() }
  return $true
}

function Get-PcTool([string]$Name, [string]$Fallback = '') {
  $c = Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($c) { return $c.Source }
  if ($Fallback -and (Test-Path $Fallback)) { return $Fallback }
  throw "can't find $Name"
}

function Test-PcVmReachable {
  $ssh = Get-PcTool 'ssh.exe'
  $r = Invoke-PcProcess -File $ssh -ArgumentList @('-o', 'ConnectTimeout=10', '-o', 'BatchMode=yes', '-o', 'LogLevel=ERROR', $script:PcCfg.Vm, 'hostname') -TimeoutMinutes 1
  return (-not $r.TimedOut -and $r.ExitCode -eq 0 -and $r.StdOut.Trim() -ne '')
}

# ---------------------------------------------------------------------------------------------
# Android: adb devices, the NAS emulator, a live script's parameters, and CI-built APKs.

function Get-PcAdb {
  Get-PcTool 'adb.exe' $(if (Test-Path "$($script:PcCfg.AndroidSdk)\platform-tools\adb.exe") { "$($script:PcCfg.AndroidSdk)\platform-tools\adb.exe" } else { 'X:\ai.tools\bin\platform-tools\adb.exe' })
}

# `adb devices` output -> @{ Serial; State } per device line.
function ConvertFrom-PcAdbDevices([string]$Text) {
  foreach ($l in ("$Text" -split "`r?`n")) {
    if ($l -match '^\s*$' -or $l -match '^List of devices' -or $l -match '^\*') { continue }
    $m = [regex]::Match($l, '^(\S+)\s+(\S+)')
    if ($m.Success) { @{ Serial = $m.Groups[1].Value; State = $m.Groups[2].Value } }
  }
}

# The phone's serial: the one ready device that isn't the NAS emulator or a local emulator. '' when
# there is none, or more than one phone (never guess which). Wireless debugging often lists one phone
# twice (its mDNS name and the ip:port of a manual `adb connect`): $HwSerial (serial -> the device's
# own serial number, a scriptblock) tells those apart, and one phone listed twice counts as one.
function Select-PcPhoneSerial($Devices, [scriptblock]$HwSerial = $null) {
  $p = @(@($Devices) | Where-Object { $_ -and $_.State -eq 'device' -and $_.Serial -ne $script:PcCfg.EmuSerial -and $_.Serial -notlike 'emulator-*' })
  if ($p.Count -eq 1) { return $p[0].Serial }
  if ($p.Count -lt 2 -or -not $HwSerial) { return '' }
  $hw = @($p | ForEach-Object { "$(& $HwSerial $_.Serial)".Trim() })
  if (@($hw | Where-Object { -not $_ }).Count -or @($hw | Select-Object -Unique).Count -ne 1) { return '' }
  return (@($p | ForEach-Object { $_.Serial } | Sort-Object))[0]
}

function Get-PcPhoneSerial {
  try {
    $adb = Get-PcAdb
    $r = Invoke-PcProcess -File $adb -ArgumentList @('devices') -TimeoutMinutes 1
    if ($r.TimedOut -or $r.ExitCode -ne 0) { return '' }
    $hw = {
      param([string]$Serial)
      $g = Invoke-PcProcess -File $adb -ArgumentList @('-s', $Serial, 'get-serialno') -TimeoutMinutes 1
      if ($g.TimedOut -or $g.ExitCode -ne 0) { return '' }
      return $g.StdOut.Trim()
    }
    return (Select-PcPhoneSerial @(ConvertFrom-PcAdbDevices $r.StdOut) $hw)
  } catch { return '' }
}

# The NAS emulator answers and has finished booting (adb answering is not enough).
function Test-PcEmulatorReady {
  try {
    $adb = Get-PcAdb
    Invoke-PcProcess -File $adb -ArgumentList @('connect', $script:PcCfg.EmuSerial) -TimeoutMinutes 1 | Out-Null
    $r = Invoke-PcProcess -File $adb -ArgumentList @('-s', $script:PcCfg.EmuSerial, 'shell', 'getprop', 'sys.boot_completed') -TimeoutMinutes 1
    return (-not $r.TimedOut -and $r.ExitCode -eq 0 -and $r.StdOut.Trim() -eq '1')
  } catch { return $false }
}

# What a live script declares, read from its text without running it: its parameter names (the
# gateway passes -Exe, -Apk and -Serial only to a script that takes them) and whether it needs
# PowerShell 7. ParamInfo is @{ Name; Switch } per parameter, for Test-PcLiveArgBinding. UsesAdb:
# the script mentions adb or declares -Adb, -Apk or -Serial, so it can reach a phone.
# Returns @{ Ok; Error; Params; ParamInfo; NeedsPwsh7; UsesAdb }.
function Get-PcScriptInfo([string]$Path) {
  $tokens = $null; $errs = $null
  $ast = [System.Management.Automation.Language.Parser]::ParseFile($Path, [ref]$tokens, [ref]$errs)
  $text = [IO.File]::ReadAllText($Path)
  $pwsh7 = ($text -match 'PSVersion\.Major\s+-lt\s+[67]\b' -or $text -match '(?im)^\s*#requires\s+-version\s+[67]')
  if ($ast.ScriptRequirements -and $ast.ScriptRequirements.RequiredPSVersion -and $ast.ScriptRequirements.RequiredPSVersion.Major -ge 6) { $pwsh7 = $true }
  $adb = ($text -match '(?i)\badb\b')
  if (-not $ast.ParamBlock -and $errs -and $errs.Count) { return @{ Ok = $false; Error = "can't read the script's parameters: it doesn't parse"; Params = @(); ParamInfo = @(); NeedsPwsh7 = $pwsh7; UsesAdb = $adb } }
  $names = @(); $info = @()
  if ($ast.ParamBlock) {
    foreach ($p in $ast.ParamBlock.Parameters) {
      $names += $p.Name.VariablePath.UserPath
      $info += @{ Name = $p.Name.VariablePath.UserPath; Switch = ($p.StaticType -eq [System.Management.Automation.SwitchParameter]) }
    }
  }
  if (@($names | Where-Object { @('Adb', 'Apk', 'Serial') -contains $_ }).Count) { $adb = $true }
  return @{ Ok = $true; Error = ''; Params = $names; ParamInfo = $info; NeedsPwsh7 = $pwsh7; UsesAdb = $adb }
}

# Gradle's JUnit XML reports for testDebugUnitTest under $Wt: @{ N; Fail; Skip; Failed; All }, with
# one "ok      / FAILED  / skipped " line per test in All. A report that doesn't parse is skipped.
function Read-PcJUnitResults([string]$Wt) {
  $res = @{ N = 0; Fail = 0; Skip = 0; Failed = New-Object Collections.Generic.List[string]; All = New-Object Collections.Generic.List[string] }
  foreach ($f in @(Get-ChildItem $Wt -Recurse -File -Filter 'TEST-*.xml' -ErrorAction SilentlyContinue | Where-Object { $_.FullName -match '\\build\\test-results\\testDebugUnitTest\\' })) {
    try { $x = [xml](Get-Content $f.FullName -Raw) } catch { continue }
    foreach ($tc in @($x.SelectNodes('//testcase'))) {
      $name = "$($tc.GetAttribute('classname')).$($tc.GetAttribute('name'))"
      $res.N++
      if ($tc.SelectSingleNode('failure') -or $tc.SelectSingleNode('error')) { $res.Fail++; $res.Failed.Add($name); $res.All.Add("FAILED  $name") }
      elseif ($tc.SelectSingleNode('skipped')) { $res.Skip++; $res.All.Add("skipped $name") }
      else { $res.All.Add("ok      $name") }
    }
  }
  return $res
}

# Downloads the debug-apks artifact of the newest successful CI run of brim-android's $Branch into
# $Dest and returns @{ Path; RunId; Sha; Name } for app-<abi>-debug.apk. Mehdi's own repo's build
# output; every value goes to gh as a separate, validated argument.
function Get-PcCiApk([string]$Branch, [string]$Abi, [string]$Dest) {
  if (-not (Test-PcBranchName $Branch)) { throw "'$Branch' is not a valid branch name" }
  if ($Abi -cnotmatch $script:PcRx.Abi) { throw "abi '$Abi' is not arm64-v8a or x86_64" }
  $r = Invoke-PcGh @('run', 'list', '--repo', $script:PcCfg.AndroidRepo, '--workflow', $script:PcCfg.AndroidCi, '--branch', $Branch,
    '--status', 'success', '--limit', '1', '--json', 'databaseId,headSha')
  $runs = @(ConvertFrom-PcJsonList $r.StdOut)
  if ($runs.Count -eq 0) { throw "brim-android has no successful CI run on $Branch" }
  $id = "$($runs[0].databaseId)"
  if ($id -notmatch '^[0-9]{1,20}$') { throw 'gh gave a run id that is not a number' }
  if (Test-Path $Dest) { Remove-Item $Dest -Recurse -Force }
  New-Item -ItemType Directory $Dest -Force | Out-Null
  Invoke-PcGh @('run', 'download', $id, '--repo', $script:PcCfg.AndroidRepo, '--name', $script:PcCfg.AndroidArtifact, '--dir', $Dest) -TimeoutMinutes 10 | Out-Null
  $want = "app-$Abi-debug.apk"
  $all = @(Get-ChildItem $Dest -Recurse -File -ErrorAction SilentlyContinue)
  $hits = @($all | Where-Object { $_.Name -eq $want })
  if ($hits.Count -ne 1) { throw "the $($script:PcCfg.AndroidArtifact) artifact of run $id has no single $want (it holds: $(($all | ForEach-Object { $_.Name }) -join ', '))" }
  return @{ Path = $hits[0].FullName; RunId = $id; Sha = "$($runs[0].headSha)"; Name = $want }
}

# DLL names a PE file imports (normal and delay-load). Used to catch a build that needs the
# Visual C++ runtime again (#91).
function Get-PcPeImports([string]$Path) {
  $b = [IO.File]::ReadAllBytes($Path)
  $pe = [BitConverter]::ToInt32($b, 0x3C)
  if ([BitConverter]::ToUInt32($b, $pe) -ne 0x00004550) { throw "$Path is not a PE file" }
  $coff = $pe + 4
  $nSec = [BitConverter]::ToUInt16($b, $coff + 2)
  $optSize = [BitConverter]::ToUInt16($b, $coff + 16)
  $opt = $coff + 20
  $magic = [BitConverter]::ToUInt16($b, $opt)
  $dd = if ($magic -eq 0x20b) { $opt + 112 } else { $opt + 96 }
  $secs = @()
  $s = $opt + $optSize
  for ($i = 0; $i -lt $nSec; $i++) {
    $o = $s + 40 * $i
    $secs += @{ Va = [BitConverter]::ToUInt32($b, $o + 12); Size = [Math]::Max([BitConverter]::ToUInt32($b, $o + 8), [BitConverter]::ToUInt32($b, $o + 16)); Raw = [BitConverter]::ToUInt32($b, $o + 20) }
  }
  $toOff = {
    param([uint32]$rva)
    foreach ($x in $secs) { if ($rva -ge $x.Va -and $rva -lt $x.Va + $x.Size) { return [int]($rva - $x.Va + $x.Raw) } }
    return -1
  }
  $readName = {
    param([int]$off)
    $e = $off
    while ($e -lt $b.Length -and $b[$e] -ne 0) { $e++ }
    return [Text.Encoding]::ASCII.GetString($b, $off, $e - $off)
  }
  $names = New-Object Collections.Generic.List[string]
  foreach ($d in @(@{ Idx = 1; Step = 20; NameAt = 12 }, @{ Idx = 13; Step = 32; NameAt = 4 })) {
    $rva = [BitConverter]::ToUInt32($b, $dd + 8 * $d.Idx)
    if ($rva -eq 0) { continue }
    $off = & $toOff $rva
    if ($off -lt 0) { continue }
    for ($j = 0; $j -lt 4096; $j++) {
      $nameRva = [BitConverter]::ToUInt32($b, $off + $j * $d.Step + $d.NameAt)
      if ($nameRva -eq 0) { break }
      $no = & $toOff $nameRva
      if ($no -ge 0) { $names.Add((& $readName $no)) }
    }
  }
  return ,$names.ToArray()
}

# ---------------------------------------------------------------------------------------------
# git and GitHub. gh is logged in as mehdiacho on the PC. Bodies always go through a file.

function Invoke-PcGit([string[]]$GitArgs, [string]$Dir = '', [double]$TimeoutMinutes = 10, [switch]$AllowFail) {
  $git = Get-PcTool 'git.exe'
  $all = @()
  if ($Dir) { $all += @('-C', $Dir) }
  $all += $GitArgs
  $r = Invoke-PcProcess -File $git -ArgumentList $all -TimeoutMinutes $TimeoutMinutes -Environment @{ GIT_TERMINAL_PROMPT = '0' }
  if (-not $AllowFail -and ($r.TimedOut -or $r.ExitCode -ne 0)) {
    throw "git $($GitArgs[0]) failed (exit $($r.ExitCode)): $(($r.StdErr + $r.StdOut).Trim())"
  }
  return $r
}

function Invoke-PcGh([string[]]$GhArgs, [switch]$AllowFail, [double]$TimeoutMinutes = 3) {
  $gh = Get-PcTool 'gh.exe'
  $r = Invoke-PcProcess -File $gh -ArgumentList $GhArgs -TimeoutMinutes $TimeoutMinutes -Environment @{ GH_PROMPT_DISABLED = '1'; NO_COLOR = '1'; GH_NO_UPDATE_NOTIFIER = '1' }
  if (-not $AllowFail -and ($r.TimedOut -or $r.ExitCode -ne 0)) {
    throw "gh $($GhArgs[0]) $($GhArgs[1]) failed (exit $($r.ExitCode)): $(($r.StdErr).Trim())"
  }
  return $r
}

function Get-PcOpenRequests {
  $r = Invoke-PcGh @('issue', 'list', '--repo', $script:PcCfg.Repo, '--label', 'pc-request', '--state', 'open', '--limit', '100', '--json', 'number,title,body,labels,state')
  foreach ($i in (ConvertFrom-PcJsonList $r.StdOut)) { ConvertTo-PcIssue $i }
}

function ConvertTo-PcIssue($i) {
  @{ number = [int]$i.number; title = "$($i.title)"; body = "$($i.body)"; state = "$($i.state)"; labels = @(@($i.labels) | Where-Object { $_ } | ForEach-Object { "$($_.name)" }); labelTrusted = $null }
}

function Get-PcIssueList([string]$Label) {
  $r = Invoke-PcGh @('issue', 'list', '--repo', $script:PcCfg.Repo, '--label', $Label, '--state', 'open', '--limit', '100', '--json', 'number,labels')
  foreach ($i in (ConvertFrom-PcJsonList $r.StdOut)) { [int]$i.number }
}

# The issue as it is now (a pass can run for a long time after it read the list).
function Get-PcIssueNow([int]$Number) {
  $r = Invoke-PcGh @('issue', 'view', "$Number", '--repo', $script:PcCfg.Repo, '--json', 'number,title,body,labels,state')
  ConvertTo-PcIssue ($r.StdOut | ConvertFrom-Json)
}

# Just before a job starts: is the issue still the one the pass read? Returns '' or why not.
# A requester cancels by closing the issue or adding a state label; an edited body is read afresh
# on the next pass.
function Test-PcStillRunnable($Old, $Now, [bool]$Force = $false) {
  $chk = $Now.Clone()
  $chk.labelTrusted = $Old.labelTrusted
  if ($Force) { $chk.labels = @($chk.labels | Where-Object { $_ -ne 'pc-needs-mehdi' }) }
  $g = Test-PcIssueGate $chk
  if ($g.Action -ne 'consider') { return $g.Reason }
  if ((("$($Now.body)") -replace "`r`n", "`n") -cne (("$($Old.body)") -replace "`r`n", "`n")) { return 'the body changed since this pass read it' }
  return ''
}

# Flattens `gh api --paginate --slurp` (an array of pages) into one list.
function Get-PcApiList([string]$Path) {
  $r = Invoke-PcGh @('api', '--paginate', '--slurp', $Path)
  $pages = $r.StdOut | ConvertFrom-Json
  foreach ($p in @($pages)) { foreach ($x in @($p)) { $x } }
}

function Get-PcComments([int]$Number) { Get-PcApiList "repos/$($script:PcCfg.Repo)/issues/$Number/comments?per_page=100" }

# Who last added the pc-request label, and whether they may push to the repo (and to every repo in
# $AlsoRepos: a brim-android request runs that repo's code, so its labeller must be able to push
# there too). Only collaborators can add labels, but this also refuses bots (the feedback Worker)
# should one ever gain the right.
function Test-PcLabelTrusted([int]$Number, [string[]]$AlsoRepos = @()) {
  $events = @(Get-PcApiList "repos/$($script:PcCfg.Repo)/issues/$Number/events?per_page=100" |
    Where-Object { $_.event -eq 'labeled' -and $_.label -and $_.label.name -eq 'pc-request' })
  if ($events.Count -eq 0) { return $false }
  $actor = $events[-1].actor
  if (-not $actor -or $actor.type -ne 'User' -or $actor.login -match '\[bot\]$') { return $false }
  $login = "$($actor.login)"
  if ($login -cnotmatch '^[A-Za-z0-9-]{1,39}$') { return $false }
  foreach ($repo in (@($script:PcCfg.Repo) + @($AlsoRepos | Where-Object { $_ }))) {
    $p = Invoke-PcGh @('api', "repos/$repo/collaborators/$login/permission", '--jq', '.permission') -AllowFail
    if (-not ($p.ExitCode -eq 0 -and @('admin', 'maintain', 'write') -contains $p.StdOut.Trim())) { return $false }
  }
  return $true
}

function Write-PcBodyFile([string]$Text) {
  $f = Join-Path ([IO.Path]::GetTempPath()) ("pcgw-" + [guid]::NewGuid().ToString('N') + '.md')
  [IO.File]::WriteAllText($f, $Text, (New-Object Text.UTF8Encoding $false))
  return $f
}

function Add-PcComment([int]$Number, [string]$Body) {
  $Body = Limit-PcText (Invoke-PcScrub -Text $Body -Secrets $script:PcSecrets) $script:PcCfg.MaxComment
  $f = Write-PcBodyFile $Body
  try { Invoke-PcGh @('issue', 'comment', "$Number", '--repo', $script:PcCfg.Repo, '--body-file', $f) | Out-Null }
  finally { Remove-Item $f -ErrorAction SilentlyContinue }
}

# Posts a note once per issue and key: the hidden marker is looked for before posting again.
function Add-PcNoteOnce([int]$Number, [string]$Key, [string]$Body) {
  $marker = "<!-- pc-note v1 key=$Key -->"
  $have = @(Get-PcComments $Number | Where-Object { "$($_.body)".StartsWith($marker) })
  if ($have.Count -gt 0) { return $false }
  Add-PcComment $Number ($marker + "`n" + $Body)
  return $true
}

function Set-PcLabels([int]$Number, [string[]]$Add = @(), [string[]]$Remove = @()) {
  $a = @('issue', 'edit', "$Number", '--repo', $script:PcCfg.Repo)
  foreach ($l in $Add) { $a += @('--add-label', $l) }
  foreach ($l in $Remove) { $a += @('--remove-label', $l) }
  if ($Add.Count + $Remove.Count -gt 0) { Invoke-PcGh $a | Out-Null }
}

function Close-PcIssue([int]$Number, [string]$Reason = 'completed') {
  Invoke-PcGh @('issue', 'close', "$Number", '--repo', $script:PcCfg.Repo, '--reason', $Reason) -AllowFail | Out-Null
}

# Where a repo's clone lives: brim-src in the gateway root (pc-results hangs off it too),
# brim-android in its own folder.
function Get-PcClonePath([string]$Repo = 'brim-src') {
  if ($Repo -eq 'brim-android') { return (Join-Path $script:PcCfg.AndroidRoot 'repo') }
  return (Get-PcPath 'repo')
}

# The gateway's own clones. Worktrees for jobs (and, for brim-src, the pc-results branch) hang off them.
function Initialize-PcRepo([string]$Repo = 'brim-src') {
  $repo = Get-PcClonePath $Repo
  $url = $script:PcCfg.RepoUrl
  if ($Repo -eq 'brim-android') { $url = $script:PcCfg.AndroidUrl }
  if (-not (Test-Path (Join-Path $repo '.git'))) {
    New-Item -ItemType Directory (Split-Path $repo) -Force | Out-Null
    Invoke-PcGit @('clone', '--quiet', '--no-checkout', $url, $repo) -TimeoutMinutes $script:PcCfg.Timeouts.fetch | Out-Null
  }
  return $repo
}

function Update-PcRepo([string]$Repo = 'brim-src') {
  $repo = Initialize-PcRepo $Repo
  Invoke-PcGit @('fetch', '--prune', '--quiet', 'origin') $repo -TimeoutMinutes $script:PcCfg.Timeouts.fetch | Out-Null
  return $repo
}

# Checks the commit is on the branch as pushed, then makes a clean detached worktree at it.
function New-PcWorktree([string]$Branch, [string]$Commit, [string]$Name, [string]$Repo = 'brim-src') {
  $repo = Update-PcRepo $Repo
  $chk = Invoke-PcGit @('check-ref-format', '--branch', $Branch) $repo -AllowFail
  if ($chk.ExitCode -ne 0) { throw "branch '$Branch' is not a valid branch name" }
  $ref = "refs/remotes/origin/$Branch"
  if ((Invoke-PcGit @('rev-parse', '--verify', '--quiet', $ref) $repo -AllowFail).ExitCode -ne 0) { throw "branch '$Branch' is not on origin" }
  if ((Invoke-PcGit @('cat-file', '-e', "$Commit^{commit}") $repo -AllowFail).ExitCode -ne 0) { throw "commit $Commit is not in the repository" }
  if ((Invoke-PcGit @('merge-base', '--is-ancestor', $Commit, $ref) $repo -AllowFail).ExitCode -ne 0) { throw "commit $Commit is not on origin/$Branch" }
  $wt = Get-PcWtPath $Name $Repo
  Remove-PcWorktree $Name $Repo
  New-Item -ItemType Directory (Split-Path $wt) -Force | Out-Null
  Invoke-PcGit @('worktree', 'add', '--detach', '--force', $wt, $Commit) $repo | Out-Null
  return $wt
}

function Remove-PcWorktree([string]$Name, [string]$Repo = 'brim-src') {
  $repo = Get-PcClonePath $Repo
  $wt = Get-PcWtPath $Name $Repo
  if (Test-Path (Join-Path $repo '.git')) { Invoke-PcGit @('worktree', 'remove', '--force', $wt) $repo -AllowFail | Out-Null }
  if (Test-Path $wt) { Remove-Item $wt -Recurse -Force -ErrorAction SilentlyContinue }
  if (Test-Path (Join-Path $repo '.git')) { Invoke-PcGit @('worktree', 'prune') $repo -AllowFail | Out-Null }
}

# Copies a job's staged files to <issue>/<stamp>/ on the orphan branch pc-results and pushes it.
# Returns the paths committed, relative to the branch root.
function Publish-PcResults([int]$Number, [string]$Stamp, [string]$StageDir) {
  $files = @(Get-ChildItem $StageDir -Recurse -File -ErrorAction SilentlyContinue)
  if ($files.Count -eq 0) { return @() }
  $repo = Initialize-PcRepo
  $wt = Get-PcPath 'results'
  $fetch = Invoke-PcGit @('fetch', '--quiet', 'origin', '+refs/heads/pc-results:refs/remotes/origin/pc-results') $repo -AllowFail -TimeoutMinutes 10
  $exists = $fetch.ExitCode -eq 0
  if (-not (Test-Path (Join-Path $wt '.git'))) {
    Remove-Item $wt -Recurse -Force -ErrorAction SilentlyContinue
    Invoke-PcGit @('worktree', 'prune') $repo -AllowFail | Out-Null
    Invoke-PcGit @('worktree', 'add', '--detach', '--force', '--no-checkout', $wt) $repo | Out-Null
  }
  if ($exists) {
    Invoke-PcGit @('checkout', '--quiet', '--force', '--detach', 'refs/remotes/origin/pc-results') $wt | Out-Null
  } else {
    Invoke-PcGit @('switch', '--quiet', '--orphan', "pc-results-$Stamp") $wt | Out-Null
  }
  Invoke-PcGit @('clean', '-fdxq') $wt | Out-Null
  $rel = "$Number/$Stamp"
  $dest = Join-Path $wt ($rel -replace '/', '\')
  New-Item -ItemType Directory $dest -Force | Out-Null
  $out = @()
  foreach ($f in $files) {
    $sub = $f.FullName.Substring($StageDir.TrimEnd('\').Length + 1)
    $to = Join-Path $dest $sub
    New-Item -ItemType Directory (Split-Path $to) -Force | Out-Null
    Copy-Item $f.FullName $to
    $out += "$rel/$($sub -replace '\\', '/')"
  }
  Invoke-PcGit @('add', '--', $rel) $wt | Out-Null
  Invoke-PcGit @('-c', 'user.name=mehdiacho', '-c', 'user.email=mehdiacho@gmail.com', '-c', 'core.hooksPath=NUL', '-c', 'commit.gpgsign=false',
    'commit', '--quiet', '-m', "pc-results: #$Number at $Stamp") $wt | Out-Null
  Invoke-PcGit @('push', '--quiet', 'origin', 'HEAD:refs/heads/pc-results') $wt -TimeoutMinutes 10 | Out-Null
  return $out
}

function Get-PcResultUrl([string]$Path) {
  "https://github.com/$($script:PcCfg.Repo)/blob/pc-results/$Path`?raw=true"
}
