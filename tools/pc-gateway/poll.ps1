# One pass of the PC gateway (docs/PC-GATEWAY.md). The scheduled task BrimPcGateway runs the
# installed copy every 3 minutes: it reads the open pc-request issues on brim-src, rejects bad ones,
# queues the ones waiting for a gate, runs the next job through job.ps1 and posts the result.
#   poll.ps1                   one pass; runs at most -MaxJobs jobs (1 by default: the task runs a
#                              pass every 3 minutes, and one job keeps a pass inside the task's time limit)
#   poll.ps1 -DryRun           say what it would do; changes nothing on GitHub and runs nothing
#   poll.ps1 -Once             at most one job
#   poll.ps1 -RunNeedsMehdi 97 Mehdi is here: run only #97, on this PC, now; needs and PC gate waived
#                              (a phone job still needs the phone on adb; needs: secrets never runs).
#                              Exits 1 with a message if another pass holds the gateway.
# Without Mehdi typing that, a gate file does the same for one run: the line `97 <hash>` that the
# issue's note gives, in gateway\phone-gate.txt (needs: phone) or gateway\pc-gate.txt (needs: music,
# desktop-clear). The hash is the request's: an edited request needs a new line.
#   poll.ps1 -SelfTest         offline checks of the parser, scrubber and gates; exit 1 on failure
param([switch]$DryRun, [switch]$Once, [switch]$SelfTest, [int]$RunNeedsMehdi = 0, [int]$MaxJobs = 1)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
try { [Console]::OutputEncoding = New-Object Text.UTF8Encoding $false } catch { }

# ---------------------------------------------------------------------------------------------
# Self-test

function Invoke-PcSelfTest {
  $script:PcQuiet = $true
  $script:fails = 0
  $script:passes = 0
  function Check([bool]$Cond, [string]$Name) {
    if ($Cond) { $script:passes++ } else { $script:fails++; Write-Host "FAIL: $Name" }
  }
  $sha = 'a' * 40
  function Body([string[]]$Fields, [string]$After = 'what should be true') {
    "Some intro.`r`n`r`n" + '```pc-request' + "`r`n" + ($Fields -join "`r`n") + "`r`n" + '```' + "`r`n`r`n" + $After
  }
  $base = @('kind: build', 'branch: claude/foo-1', "commit: $sha", 'from: cloud-7f3a (Claude Code, cloud)')
  $liveBase = @('kind: live', 'branch: phase3', "commit: $sha", 'script: bench/live/tabs-test.ps1', 'args: -Pages 0,2 -Baseline', 'from: cloud-7f3a (Claude Code, cloud)')
  function Parse([string[]]$Fields) { ConvertFrom-PcRequest (Body $Fields) }
  function Rejects([string[]]$Fields, [string]$Name) { $p = Parse $Fields; Check (-not $p.Ok -and $p.Error) "rejects: $Name" }

  # Parser: valid blocks
  $p = Parse $base
  Check ($p.Ok) 'valid build block parses'
  Check ($p.Ok -and $p.Request.kind -eq 'build' -and $p.Request.branch -eq 'claude/foo-1' -and $p.Request.commit -eq $sha) 'build fields come through'
  Check ($p.Ok -and $p.Text -eq 'what should be true') 'free text after the block is kept apart'
  $p = Parse $liveBase
  Check ($p.Ok -and $p.Request.where -eq 'vm' -and $p.Request.needs -eq 'none' -and $p.Request.args -eq '-Pages 0,2 -Baseline') 'live block parses with defaults vm/none'
  $p = Parse ($liveBase + @('where: either', 'reply: 91'))
  Check ($p.Ok -and $p.Request.where -eq 'either' -and $p.Request.reply -eq '91') 'live with where and reply'
  $p = Parse ($liveBase + @('needs: phone'))
  Check ($p.Ok -and $p.Request.where -eq 'pc') 'needs other than none forces where: pc'
  $p = Parse (@('kind: test', 'branch: phase3', "commit: $sha", 'args: notch::layout', 'from: x'))
  Check ($p.Ok -and $p.Request.args -eq 'notch::layout') 'test with a filter parses'
  $p = Parse (@('kind: ask', 'branch: phase3', "commit: $sha", 'from: cloud-1'))
  Check ($p.Ok) 'ask parses'
  $p = ConvertFrom-PcRequest ('```pc-request' + "`n" + ($base -join "`n") + "`n" + '```')
  Check ($p.Ok -and $p.Text -eq '') 'block at the very end, LF only'

  # Parser: missing, doubled or malformed blocks
  $p = ConvertFrom-PcRequest 'just some text, no block'
  Check (-not $p.Ok) 'rejects: missing block'
  $p = ConvertFrom-PcRequest ''
  Check (-not $p.Ok) 'rejects: empty body'
  $p = ConvertFrom-PcRequest ((Body $base) + "`n" + (Body $base))
  Check (-not $p.Ok -and $p.Error -match 'more than one') 'rejects: two blocks'
  $p = ConvertFrom-PcRequest ('```pc-request' + "`n" + ($base -join "`n"))
  Check (-not $p.Ok) 'rejects: unclosed block'
  $p = ConvertFrom-PcRequest ("  ``````pc-request`n" + ($base -join "`n") + "`n``````")
  Check (-not $p.Ok) 'rejects: indented fence'
  $p = ConvertFrom-PcRequest ((Body $base) + "`n~~~pc-request`nkind: ask`n~~~")
  Check (-not $p.Ok) 'rejects: second block in a tilde fence'
  Rejects ($base + @('kind: test')) 'duplicate key'
  Rejects ($base + @('colour: red')) 'unknown key'
  Rejects ($base + @('Kind: build')) 'upper-case key'
  Rejects (@('branch: phase3', "commit: $sha", 'from: x')) 'missing kind'
  Rejects (@('kind: build', "commit: $sha", 'from: x')) 'missing branch'
  Rejects (@('kind: build', 'branch: phase3', 'from: x')) 'missing commit'
  Rejects (@('kind: build', 'branch: phase3', "commit: $sha")) 'missing from'

  # Parser: injection attempts, field by field
  Rejects (@('kind: build; rm -rf /', 'branch: phase3', "commit: $sha", 'from: x')) 'kind with ; rm'
  Rejects (@('kind: deploy', 'branch: phase3', "commit: $sha", 'from: x')) 'unknown kind'
  foreach ($b in @('phase3; rm -rf /', 'phase3`whoami`', 'phase3$(calc)', '-delete', '../main', 'a..b', 'feat/x.lock', 'a b', 'feat//x', 'x/', ("ph" + [char]0x0430 + "se3"), 'a|b', 'a&b', '.hidden', 'x/.y', '"q"', "a'b")) {
    Rejects (@('kind: build', "branch: $b", "commit: $sha", 'from: x')) "branch '$b'"
  }
  foreach ($c in @(('a' * 39), ('a' * 41), ('A' * 40), 'HEAD', ('g' * 40), (('a' * 40) + '; rm'), ('a' * 38) + '$(')) {
    Rejects (@('kind: build', 'branch: phase3', "commit: $c", 'from: x')) "commit '$c'"
  }
  foreach ($s in @('bench/live/../../x.ps1', 'bench/live/..ps1', 'bench/live/x.ps1; calc', 'bench/live/sub/x.ps1', 'bench\live\x.ps1', '/bench/live/x.ps1', 'C:/x.ps1', 'bench/live/x.ps1`', 'bench/live/$(x).ps1', 'bench/live/x.bat', 'tools/x.ps1')) {
    Rejects (@('kind: live', 'branch: phase3', "commit: $sha", "script: $s", 'from: x')) "script '$s'"
  }
  foreach ($a in @('-Pages 0,2; calc', '-Pages $(calc)', '-Pages `calc`', '-X "a"', "-X 'a'", '-X a|b', '-X a&b', '-X (1)', '-X <a', '-X a>b', '-X @a', '-X {a}', '-X a#b', '-Out C:\x', '-Out ../x', '-Exe C:\evil.exe', '-X %a%', ('-X ' + ('a' * 200)))) {
    Rejects (@('kind: live', 'branch: phase3', "commit: $sha", 'script: bench/live/x.ps1', "args: $a", 'from: x')) "live args '$a'"
  }
  $p = ConvertFrom-PcRequest ('```pc-request' + "`nkind: live`nbranch: phase3`ncommit: $sha`nscript: bench/live/x.ps1`nargs: -Pages 0`ncalc.exe`nfrom: x`n" + '```')
  Check (-not $p.Ok) 'rejects: newline in args (continuation line)'
  $p = ConvertFrom-PcRequest ('```pc-request' + "`nkind: live`nbranch: phase3`ncommit: $sha`nscript: bench/live/x.ps1`nargs: -Pages 0`rcalc`nfrom: x`n" + '```')
  Check (-not $p.Ok) 'rejects: bare CR in args'
  Rejects (@('kind: test', 'branch: phase3', "commit: $sha", 'args: a b', 'from: x')) 'test filter with a space'
  Rejects (@('kind: test', 'branch: phase3', "commit: $sha", 'args: --nocapture', 'from: x')) 'test filter that is a flag'
  Rejects (@('kind: build', 'branch: phase3', "commit: $sha", 'args: -x', 'from: x')) 'args on build'
  Rejects (@('kind: build', 'branch: phase3', "commit: $sha", 'script: bench/live/x.ps1', 'from: x')) 'script on build'
  Rejects (@('kind: build', 'branch: phase3', "commit: $sha", 'where: pc', 'from: x')) 'where on build'
  Rejects (@('kind: ask', 'branch: phase3', "commit: $sha", 'needs: phone', 'from: x')) 'needs on ask'
  Rejects ($liveBase + @('where: vm; calc')) 'where with ; calc'
  Rejects ($liveBase + @('where: cloud')) 'unknown where'
  Rejects ($liveBase + @('needs: root')) 'unknown needs'
  Rejects ($base[0..2] + @('from: x `whoami`')) 'from with backticks'
  Rejects ($base[0..2] + @('from: x $(calc)')) 'from with $()'
  Rejects ($base[0..2] + @('from: @mehdiacho please')) 'from with an @mention'
  Rejects ($base + @('reply: 12; rm')) 'reply not a number'
  Rejects ($base + @('reply: #12')) 'reply with #'

  # Second lock on live args: the PowerShell tokens
  Check ((Test-PcLiveArgTokens '-Pages 0,2 -Baseline') -eq '') 'arg tokens: switches and a comma list pass'
  Check ((Test-PcLiveArgTokens '') -eq '') 'arg tokens: empty passes'
  Check ((Test-PcLiveArgTokens '-Pages 1..3') -eq '') 'arg tokens: range passes'
  Check ((Test-PcLiveArgTokens '-X a; calc') -ne '') 'arg tokens: ; refused'
  Check ((Test-PcLiveArgTokens '-X $env:PATH') -ne '') 'arg tokens: variable refused'
  Check ((Test-PcLiveArgTokens '-X (calc)') -ne '') 'arg tokens: subexpression refused'
  Check ((Test-PcLiveArgTokens '-X "a"') -ne '') 'arg tokens: string refused'

  # Issue gate
  $ok = @{ number = 1; state = 'OPEN'; labels = @('pc-request'); body = (Body $base); labelTrusted = $true }
  Check ((Test-PcIssueGate $ok).Action -eq 'consider') 'gate: plain pc-request issue is considered'
  $q = $ok.Clone(); $q.labels = @('pc-request', 'pc-queued')
  Check ((Test-PcIssueGate $q).Action -eq 'consider') 'gate: pc-queued is looked at again'
  $q = $ok.Clone(); $q.labels = @('pc-request', 'feedback')
  Check ((Test-PcIssueGate $q).Action -eq 'skip') 'gate: feedback-labelled issue skipped'
  $q = $ok.Clone(); $q.labels = @('pc-request', 'feedback', 'bug')
  Check ((Test-PcIssueGate $q).Action -eq 'skip') 'gate: feedback bug skipped'
  $q = $ok.Clone(); $q.labels = @('bug')
  Check ((Test-PcIssueGate $q).Action -eq 'skip') 'gate: no pc-request label skipped'
  foreach ($s in @('pc-running', 'pc-done', 'pc-failed', 'pc-rejected', 'pc-needs-mehdi')) {
    $q = $ok.Clone(); $q.labels = @('pc-request', $s)
    Check ((Test-PcIssueGate $q).Action -eq 'skip') "gate: $s skipped"
  }
  $q = $ok.Clone(); $q.state = 'CLOSED'
  Check ((Test-PcIssueGate $q).Action -eq 'skip') 'gate: closed issue skipped'
  $q = $ok.Clone(); $q.body = (Body $base) + "`n_Sent from the feedback box in Brim. Triage it._"
  Check ((Test-PcIssueGate $q).Action -eq 'skip') 'gate: feedback-box body skipped even without the label'
  $q = $ok.Clone(); $q.labelTrusted = $false
  Check ((Test-PcIssueGate $q).Action -eq 'skip') 'gate: label not added by a collaborator skipped'
  $q = $ok.Clone(); $q.labelTrusted = $null
  Check ((Test-PcIssueGate $q).Action -eq 'skip') 'gate: unknown label actor skipped'

  # Gates with an injected clock and state
  $now = [datetime]'2026-10-31T14:00:00'
  $live = @{ kind = 'live'; where = 'pc'; needs = 'none' }
  $build = @{ kind = 'build'; where = ''; needs = 'none' }
  $ask = @{ kind = 'ask'; where = ''; needs = 'none' }
  function St([hashtable]$Over) {
    $s = @{ Now = $now; Paused = $false; IdleMinutes = 0; GateText = ''; Counts = $null; VmReachable = $false; ForcePc = $false }
    foreach ($k in $Over.Keys) { $s[$k] = $Over[$k] }
    $s
  }
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 25 })
  Check ($d.Action -eq 'run' -and $d.Where -eq 'pc') 'pc gate: idle 25 min opens it'
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 20 })
  Check ($d.Action -eq 'run') 'pc gate: idle exactly 20 min opens it'
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 19.9 })
  Check ($d.Action -eq 'wait' -and $d.Key -eq 'pc') 'pc gate: idle 19.9 min keeps it shut'
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 1; GateText = "open`r`n" })
  Check ($d.Action -eq 'run' -and $d.Where -eq 'pc') 'pc gate: gate file "open" opens it'
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 1; GateText = 'closed' })
  Check ($d.Action -eq 'wait') 'pc gate: gate file "closed" keeps it shut'
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 1; GateText = 'opened' })
  Check ($d.Action -eq 'wait') 'pc gate: only the exact word open counts'
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 99; Paused = $true })
  Check ($d.Action -eq 'paused') 'paused wins over an open gate'
  $d = Get-PcGateDecision $build (St @{ Paused = $true })
  Check ($d.Action -eq 'paused') 'paused stops builds too'
  $d = Get-PcGateDecision $build (St @{})
  Check ($d.Action -eq 'run') 'build runs whatever the idle time'
  $d = Get-PcGateDecision $build (St @{ Counts = @{ date = '2026-10-31'; total = 30; ask = 0 } })
  Check ($d.Action -eq 'wait' -and $d.Key -eq 'rate-20261031') 'rate: 30 jobs today means wait'
  $d = Get-PcGateDecision $build (St @{ Counts = @{ date = '2026-10-31'; total = 29; ask = 0 } })
  Check ($d.Action -eq 'run') 'rate: 29 jobs today still runs'
  $d = Get-PcGateDecision $build (St @{ Counts = [pscustomobject]@{ date = '2026-10-30'; total = 30; ask = 8 } })
  Check ($d.Action -eq 'run') 'rate: yesterday''s count does not carry over (JSON object)'
  $d = Get-PcGateDecision $ask (St @{ Counts = @{ date = '2026-10-31'; total = 9; ask = 8 } })
  Check ($d.Action -eq 'wait') 'rate: 8 asks today means the next ask waits'
  $d = Get-PcGateDecision $build (St @{ Counts = @{ date = '2026-10-31'; total = 9; ask = 8 } })
  Check ($d.Action -eq 'run') 'rate: the ask limit does not hold up builds'
  $d = Get-PcGateDecision $build (St @{ Now = [datetime]'2026-11-01T00:00:01'; Counts = @{ date = '2026-10-31'; total = 30; ask = 8 } })
  Check ($d.Action -eq 'run') 'rate: limits reset just after midnight'
  $d = Get-PcGateDecision @{ kind = 'live'; where = 'vm'; needs = 'none' } (St @{ VmReachable = $true })
  Check ($d.Action -eq 'run' -and $d.Where -eq 'vm') 'vm: reachable runs there'
  $d = Get-PcGateDecision @{ kind = 'live'; where = 'vm'; needs = 'none' } (St @{ VmReachable = $false; IdleMinutes = 99 })
  Check ($d.Action -eq 'wait' -and $d.Key -eq 'vm') 'vm: unreachable waits, never falls back to the PC'
  $d = Get-PcGateDecision @{ kind = 'live'; where = 'either'; needs = 'none' } (St @{ VmReachable = $false; IdleMinutes = 30 })
  Check ($d.Action -eq 'run' -and $d.Where -eq 'pc') 'either: vm down, PC idle runs on the PC'
  $d = Get-PcGateDecision @{ kind = 'live'; where = 'either'; needs = 'none' } (St @{ VmReachable = $false; IdleMinutes = 3 })
  Check ($d.Action -eq 'wait') 'either: vm down and PC busy waits'
  $d = Get-PcGateDecision @{ kind = 'live'; where = 'either'; needs = 'none' } (St @{ VmReachable = { $true } })
  Check ($d.Action -eq 'run' -and $d.Where -eq 'vm') 'either: vm check may be a scriptblock'
  $script:probed = $false
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 30; VmReachable = { $script:probed = $true; $true } })
  Check ($d.Where -eq 'pc' -and -not $script:probed) 'where pc never probes the VM'
  $d = Get-PcGateDecision @{ kind = 'live'; where = 'pc'; needs = 'phone' } (St @{ IdleMinutes = 99 })
  Check ($d.Action -eq 'needs-mehdi') 'needs phone goes to Mehdi, not auto-run'
  $d = Get-PcGateDecision @{ kind = 'live'; where = 'pc'; needs = 'music' } (St @{ IdleMinutes = 0; ForcePc = $true })
  Check ($d.Action -eq 'run' -and $d.Where -eq 'pc') 'Mehdi''s -RunNeedsMehdi runs it on the PC'
  $d = Get-PcGateDecision @{ kind = 'live'; where = 'vm'; needs = 'none' } (St @{ ForcePc = $true; Counts = @{ date = '2026-10-31'; total = 30; ask = 0 } })
  Check ($d.Action -eq 'wait') 'rate limit still applies when forced'

  # Scrubber
  $secret = 'S3cr3t-Value-0123456789'
  $samples = @(
    'mod.calendar.url=https://calendar.example/abc', 'mod.weather.lat=51.5', 'mod.weather.place=Somewhere',
    'mod.dock.items=C:\Apps\a.exe|C:\Apps\b.exe', 'loading webcal://example.com/x', 'fetched basic.ics ok',
    'GET https://api.example.com/v1?token=abc123', 'GET https://x.example/a?sig=zz&b=1', 'token ghp_abcdefghijklmnop',
    'gho_abcdefghijklmnop', 'github_pat_11ABCDEF', '-----BEGIN OPENSSH PRIVATE KEY-----', 'the Password is hunter2',
    "debug: value=$secret here"
  )
  foreach ($s in $samples) {
    $o = Invoke-PcScrub -Text "keep me`n$s`nkeep me too" -Secrets @($secret)
    Check ($o -eq "keep me`n[line removed by the gateway scrubber]`nkeep me too") "scrub drops: $($s.Substring(0, [Math]::Min(24, $s.Length)))"
  }
  $o = Invoke-PcScrub -Text ($samples -join "`r`n") -Secrets @($secret)
  Check ($o -notmatch 'hunter2|abc123|ghp_|calendar\.example|S3cr3t') 'scrub leaves none of the secret text'
  Check ((Invoke-PcScrub -Text "test result: ok. 12 passed`nwarning: unused" -Secrets @($secret)) -eq "test result: ok. 12 passed`nwarning: unused") 'scrub keeps ordinary lines'
  Check ((Invoke-PcScrub -Text "x $($secret.ToLower()) y" -Secrets @($secret)) -eq '[line removed by the gateway scrubber]') 'scrub matches secret values case-insensitively'
  Check ((Limit-PcText ('x' * 70000) 60000).Length -le 60000) 'comment cap holds at 60000'
  Check ((Limit-PcText 'short' 60000) -eq 'short') 'cap leaves short text alone'

  # Argument quoting round trip through a real process (no network)
  $echo = Join-Path ([IO.Path]::GetTempPath()) ('pcgw-echo-' + $PID + '.ps1')
  'foreach ($a in $args) { "<" + $a + ">" }' | Set-Content $echo -Encoding ASCII
  try {
    $vals = @('plain', 'two words', 'quote"inside', 'trail\', 'back\\slash "q"', '')
    $r = Invoke-PcProcess -File (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') -ArgumentList (@('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $echo) + $vals) -TimeoutMinutes 1
    $got = @($r.StdOut.Trim() -split "`r?`n")
    $want = @($vals | ForEach-Object { "<$_>" })
    Check (($got -join '|') -eq ($want -join '|')) "argument quoting round trip (got $($got -join '|'))"
  } finally { Remove-Item $echo -ErrorAction SilentlyContinue }

  # PE import reader on a system binary
  $imps = @(Get-PcPeImports (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'))
  Check (@($imps | Where-Object { $_ -match '^kernel32\.dll$' }).Count -eq 1) "PE imports read (got $($imps.Count))"
  # As job.ps1 uses it: assigned first, so the pipe sees names, not the one array (#107 said System.String[]).
  $np = Get-PcPeImports (Join-Path $env:SystemRoot 'System32\notepad.exe')
  $crtNames = @($np | Where-Object { $_ -match '^(vcruntime|msvcp|api-ms-win-crt|ucrtbase)' }) -join ', '
  Check ($crtNames -match '^api-ms-win-crt' -and $crtNames -notmatch 'System') "CRT imports listed by name (got '$crtNames')"

  # The ask sandbox settings
  $set = Get-Content (Join-Path $PSScriptRoot 'ask-settings.json') -Raw | ConvertFrom-Json
  $deny = @($set.permissions.deny)
  Check ($set.permissions.defaultMode -eq 'dontAsk') 'ask settings: dontAsk'
  foreach ($d in @('WebFetch', 'WebSearch', 'Bash(gh *)', 'Bash(curl *)', 'Bash(ssh *)', 'Read(~/.secrets/**)', 'Read(~/.ssh/**)')) { Check ($deny -contains $d) "ask settings deny $d" }
  Check (-not (@($set.permissions.allow) | Where-Object { $_ -match '^Bash\(\*|^Bash$|^Write$|^Edit$|^Read$' })) 'ask settings: no blanket allows'

  # The ask sandbox: no git at all for the agent (git grep -O runs a program; git diff --no-index
  # reads any file), and Bash only for pcjob.
  $allow = @($set.permissions.allow)
  Check (-not ($allow | Where-Object { $_ -match '^Bash\(\s*git' })) 'ask settings: no git command is allowed'
  Check (-not ($allow | Where-Object { $_ -match '^Bash\(' -and $_ -notmatch '^Bash\(pcjob (build|test|live) \*\)$' })) 'ask settings: Bash is only pcjob build/test/live'
  foreach ($d in @('Bash(git *)', 'Bash(* --no-index*)', 'Bash(*--open-files-in-pager*)', 'Bash(git grep *-O*)', 'Bash(powershell *)', 'Bash(cmd *)')) { Check ($deny -contains $d) "ask settings deny $d" }

  # The ask checkout must be readable under the Read deny rules (a deny beats Read(./**)), and the
  # gateway's own state, jobs and logs must not be.
  $toRule = {
    param([string]$Path)
    $q = $Path -replace '\\', '/'
    if ($q -match '^([A-Za-z]):/(.*)$') { $q = '//' + $Matches[1].ToLowerInvariant() + '/' + $Matches[2] }
    $q
  }
  $denied = {
    param([string]$Path)
    $home2 = & $toRule $HOME
    foreach ($rule in @($deny | Where-Object { $_ -match '^Read\((.+)\)$' } | ForEach-Object { $_ -replace '^Read\((.+)\)$', '$1' })) {
      $g = $rule
      if ($g.StartsWith('~/')) { $g = $home2 + $g.Substring(1) }
      if ($g -match '^//([A-Za-z]):/(.*)$') { $g = '//' + $Matches[1].ToLowerInvariant() + '/' + $Matches[2] }
      if (-not $g.StartsWith('//')) { continue }
      $rx = '^' + ([regex]::Escape($g) -replace '\\\*\\\*', '.*' -replace '\\\*', '[^/]*') + '$'
      foreach ($cand in @((& $toRule $Path), ((& $toRule $Path) + '/x'))) { if ($cand -imatch $rx) { return $true } }
    }
    return $false
  }
  Check ((Get-PcWtPath 'ask') -eq $script:PcCfg.AskWt) 'ask worktree path is PcCfg.AskWt'
  Check (-not (& $denied $script:PcCfg.AskWt)) "ask worktree $($script:PcCfg.AskWt) is not under a Read deny"
  Check (-not ($script:PcCfg.AskWt.StartsWith($script:PcCfg.Root, [StringComparison]::OrdinalIgnoreCase))) 'ask worktree is outside the gateway root'
  foreach ($x in @((Get-PcPath 'state'), (Get-PcPath 'jobs'), (Get-PcPath 'log'), $script:PcCfg.Baseline, "$HOME\.ssh\id_ed25519", "$HOME\.secrets\a.txt")) {
    Check (& $denied $x) "ask agent may not read $x"
  }
  Check ((Get-PcWtPath 'sub') -ne $script:PcCfg.AskWt -and (& $denied (Get-PcWtPath 'sub'))) 'sub-job worktree is not readable by the ask agent'

  # -Exe and the prefixes PowerShell binds to it, in any case; longer names pass.
  $lb = @('kind: live', 'branch: phase3', "commit: $sha", 'script: bench/live/x.ps1', 'from: x')
  foreach ($a in @('-exe C:x', '-EXE a', '-E a', '-Ex a', '-ex:a', '-Pages 1 -Exe', '-e')) { Rejects ($lb + @("args: $a")) "live args '$a' (Exe prefix)" }
  foreach ($a in @('-Exercise 1', '-Every 2', '-Pages 1 -Extra')) { $p = Parse ($lb + @("args: $a")); Check ($p.Ok) "live args '$a' pass (not -Exe)" }

  # PS 5.1: gh's JSON arrays unroll to the right count.
  Check (@(ConvertFrom-PcJsonList '[]').Count -eq 0) 'json list: [] is empty'
  Check (@(ConvertFrom-PcJsonList '[{"number":5}]').Count -eq 1) 'json list: one item'
  Check (@(ConvertFrom-PcJsonList '[{"number":5},{"number":7}]').Count -eq 2) 'json list: two items'
  Check (@(ConvertFrom-PcJsonList '').Count -eq 0) 'json list: empty output'
  & {
    $script:ghOut = '[]'
    function Invoke-PcGh([string[]]$GhArgs, [switch]$AllowFail) { [pscustomobject]@{ ExitCode = 0; TimedOut = $false; StdOut = $script:ghOut; StdErr = '' } }
    Check (@(Get-PcIssueList 'pc-running').Count -eq 0) 'issue list: no pc-running issues gives nothing (no fake #0)'
    Check (@(Get-PcOpenRequests).Count -eq 0) 'open requests: none gives nothing'
    $script:ghOut = '[{"number":5,"labels":[{"name":"pc-running"}]}]'
    $l = @(Get-PcIssueList 'pc-running')
    Check ($l.Count -eq 1 -and $l[0] -eq 5) 'issue list: one issue'
    $script:ghOut = '[{"number":5,"labels":[]},{"number":7,"labels":[]}]'
    $l = @(Get-PcIssueList 'pc-running')
    Check ($l.Count -eq 2 -and $l[1] -eq 7) 'issue list: two issues'
    $script:ghOut = '[{"number":5,"title":"t","body":"b","state":"OPEN","labels":[{"name":"pc-request"}]},{"number":7,"title":"u","body":"c","state":"OPEN","labels":[]}]'
    $o = @(Get-PcOpenRequests)
    Check ($o.Count -eq 2 -and $o[0].number -eq 5 -and $o[0].labels[0] -eq 'pc-request' -and $o[1].labels.Count -eq 0) 'open requests: two issues with their labels'
    $script:ghOut = '{"number":9,"title":"t","body":"b2","state":"CLOSED","labels":[{"name":"pc-request"}]}'
    $now = Get-PcIssueNow 9
    Check ($now.number -eq 9 -and $now.state -eq 'CLOSED') 'issue now: one issue view parses'
  }

  # Re-check just before a job starts: cancelled, relabelled or edited issues don't run.
  $old = @{ number = 3; state = 'OPEN'; labels = @('pc-request'); body = (Body $base); labelTrusted = $true }
  $cur = $old.Clone(); $cur.labelTrusted = $null
  Check ((Test-PcStillRunnable $old $cur) -eq '') 'still runnable: unchanged issue runs'
  $cur = $old.Clone(); $cur.state = 'CLOSED'
  Check ((Test-PcStillRunnable $old $cur) -ne '') 'still runnable: closed meanwhile is skipped'
  $cur = $old.Clone(); $cur.labels = @('pc-request', 'pc-rejected')
  Check ((Test-PcStillRunnable $old $cur) -ne '') 'still runnable: pc-rejected added meanwhile is skipped'
  $cur = $old.Clone(); $cur.labels = @('pc-request', 'feedback')
  Check ((Test-PcStillRunnable $old $cur) -ne '') 'still runnable: feedback label added meanwhile is skipped'
  $cur = $old.Clone(); $cur.body = (Body ($base[0..2] + @('from: someone else')))
  Check ((Test-PcStillRunnable $old $cur) -match 'body changed') 'still runnable: edited body is skipped'
  $cur = $old.Clone(); $cur.body = ($old.body -replace "`r`n", "`n")
  Check ((Test-PcStillRunnable $old $cur) -eq '') 'still runnable: line endings alone are no change'
  $cur = $old.Clone(); $cur.labels = @('pc-request', 'pc-needs-mehdi')
  Check ((Test-PcStillRunnable $old $cur $true) -eq '') 'still runnable: -RunNeedsMehdi waives pc-needs-mehdi'

  # A locked workstation shuts the PC gate.
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 99; Locked = $true })
  Check ($d.Action -eq 'wait' -and $d.Key -eq 'pc-locked') 'pc gate: locked PC waits, however idle'
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 0; GateText = 'open'; Locked = $true })
  Check ($d.Action -eq 'wait') 'pc gate: locked PC waits even with the gate file open'
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 0; Locked = $true; ForcePc = $true })
  Check ($d.Action -eq 'run') 'pc gate: -RunNeedsMehdi is not held back by the lock check'
  $d = Get-PcGateDecision @{ kind = 'live'; where = 'vm'; needs = 'none' } (St @{ VmReachable = $true; Locked = $true })
  Check ($d.Action -eq 'run' -and $d.Where -eq 'vm') 'vm runs while the PC is locked'
  Check ((Test-PcLocked) -is [bool]) 'lock check returns a bool'

  # Usage limits: the ask is queued again, and asks wait for a while.
  Check (Test-PcAskRetryable ([pscustomobject]@{ is_error = $true; result = 'Claude AI usage limit reached|1761930000' })) 'ask retry: usage limit'
  Check (Test-PcAskRetryable ([pscustomobject]@{ is_error = $true; result = 'x'; api_error_status = 429 })) 'ask retry: 429'
  Check (Test-PcAskRetryable ([pscustomobject]@{ is_error = $true; result = 'API Error: 529 Overloaded' })) 'ask retry: overloaded'
  Check (-not (Test-PcAskRetryable ([pscustomobject]@{ is_error = $true; result = 'max turns reached' }))) 'ask retry: other errors are final'
  Check (-not (Test-PcAskRetryable ([pscustomobject]@{ is_error = $false; result = 'rate limit discussed in the answer' }))) 'ask retry: a good answer is not retried'
  Check (-not (Test-PcAskRetryable $null)) 'ask retry: no result is final'
  $d = Get-PcGateDecision $ask (St @{ AskHoldUntil = $now.AddMinutes(10) })
  Check ($d.Action -eq 'wait' -and $d.Key -eq 'ask-hold') 'ask hold: asks wait while it lasts'
  $d = Get-PcGateDecision $ask (St @{ AskHoldUntil = $now.AddMinutes(-1) })
  Check ($d.Action -eq 'run') 'ask hold: asks run once it is over'
  $d = Get-PcGateDecision $build (St @{ AskHoldUntil = $now.AddMinutes(10) })
  Check ($d.Action -eq 'run') 'ask hold: builds are not held'

  # State files, in a throwaway gateway root.
  $oldRoot = $script:PcCfg.Root
  $tmp = Join-Path ([IO.Path]::GetTempPath()) ('pcgw-selftest-' + $PID)
  try {
    $script:PcCfg.Root = $tmp
    Add-PcCount 'ask'; Add-PcCount 'ask'; Add-PcCount 'build'; Add-PcCount 'ask' -1
    $c = Read-PcCounts
    Check ([int]$c.total -eq 2 -and [int]$c.ask -eq 1) "counts: a requeued ask gives its slot back (got $($c.total)/$($c.ask))"
    Add-PcCount 'ask' -5
    $c = Read-PcCounts
    Check ([int]$c.total -eq 0 -and [int]$c.ask -eq 0) 'counts: never below zero'
    Set-PcAskHold 30
    $h = Get-PcAskHold
    Check ($h -and $h -gt (Get-Date).AddMinutes(29) -and $h -lt (Get-Date).AddMinutes(31)) 'ask hold: written and read back'

    # settings.txt backup: a backup left by a killed run is put back, never overwritten.
    $s = Join-Path $tmp 'settings.txt'; $b = Join-Path $tmp 'state\settings.backup'
    'REAL' | Set-Content $s
    Check ((Save-PcSettingsBackup $s $b) -eq 'saved' -and (Get-Content $b) -eq 'REAL') 'settings: first run backs up the real settings'
    'TEST' | Set-Content $s
    Check ((Save-PcSettingsBackup $s $b) -eq 'restored-stale') 'settings: a left-over backup is noticed'
    Check ((Get-Content $b) -eq 'REAL' -and (Get-Content $s) -eq 'REAL') 'settings: left-over backup kept and put back, not overwritten by test settings'
    'TEST' | Set-Content $s
    Check ((Restore-PcSettingsBackup $s $b) -and (Get-Content $s) -eq 'REAL' -and -not (Test-Path $b)) 'settings: restore puts the real settings back and drops the backup'
    Check (-not (Restore-PcSettingsBackup $s $b)) 'settings: restore with no backup does nothing'

    # Repair finds the newest job folder for an issue.
    foreach ($j in @('12-20261030-100000', '12-20261031-090000', '121-20261031-100000')) { New-Item -ItemType Directory (Join-Path $tmp "jobs\$j") -Force | Out-Null }
    Check ((Split-Path (Get-PcLastJobDir 12) -Leaf) -eq '12-20261031-090000') 'repair: newest job folder of #12 (not #121)'
    Check ($null -eq (Get-PcLastJobDir 13)) 'repair: no job folder'
  } finally {
    $script:PcCfg.Root = $oldRoot
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
  }

  # Posting retries, and a repair doesn't post a result twice.
  $script:tries = 0
  $v = Invoke-PcRetry { $script:tries++; if ($script:tries -lt 3) { throw 'flaky' }; 'ok' } -Tries 3 -DelaySeconds 0 -What 'test'
  Check ($v -eq 'ok' -and $script:tries -eq 3) 'retry: succeeds on the third try'
  $threw = $false
  try { Invoke-PcRetry { throw 'down' } -Tries 2 -DelaySeconds 0 -What 'test' | Out-Null } catch { $threw = $true }
  Check $threw 'retry: gives up and throws after the last try'
  & {
    $script:posted = 0; $script:labelled = 0; $script:hasMarker = $true
    function Start-Sleep { }
    function Get-PcComments([int]$Number) { if ($script:hasMarker) { @([pscustomobject]@{ body = "<!-- pc-result v1 issue=$Number status=pass -->`nx" }) } }
    function Add-PcComment([int]$Number, [string]$Body) { $script:posted++ }
    function Set-PcLabels([int]$Number, [string[]]$Add = @(), [string[]]$Remove = @()) { $script:labelled++; if ($script:labelled -eq 1) { throw 'HTTP 502' } }
    function Close-PcIssue([int]$Number, [string]$Reason) { }
    Complete-PcIssue 4 'pass' 'body' -SkipCommentIfPosted
    Check ($script:posted -eq 0 -and $script:labelled -eq 2) 'repair: result already posted is not posted again; labels retried'
    $script:hasMarker = $false; $script:labelled = 1
    Complete-PcIssue 4 'pass' 'body' -SkipCommentIfPosted
    Check ($script:posted -eq 1) 'repair: a missing result is posted'
  }

  # The live runner: no VM lock held around vm-run.ps1 (it locks itself), secrets kept from children.
  $jobText = Get-Content (Join-Path $PSScriptRoot 'job.ps1') -Raw
  Check ($jobText -notmatch "Wait-PcMutex\s+'Global\\BrimVmTest'") 'job.ps1 does not take Global\BrimVmTest itself (vm-run.ps1 does)'
  Check ($jobText -match 'BASH_MAX_TIMEOUT_MS' -and $jobText -match 'BASH_DEFAULT_TIMEOUT_MS') 'ask agent gets a Bash timeout long enough for pcjob'
  Check ($jobText -match 'Global\\BrimPcGatewaySub') 'sub-jobs are serialised'
  Check ($jobText -match '\$raw = Join-Path \(Get-PcPath ''jobs''\)') 'sub-job raw logs live outside .pc-out'
  foreach ($v in @('CLAUDE_CODE_OAUTH_TOKEN', 'BRIM_GW_ASK_TOKEN', 'ANTHROPIC_API_KEY', 'GH_TOKEN')) { Check ($script:PcCfg.ChildUnset -contains $v) "children never get $v" }
  Check ($script:PcCfg.JobLimit.live -ge $script:PcCfg.Timeouts.fetch + $script:PcCfg.Timeouts.build + $script:PcCfg.Timeouts.test + 2 * ($script:PcCfg.Timeouts.live - 5) + 10) 'live job limit covers build, test, VM lock wait and run'
  Check ($MaxJobs -eq 1 -or $Once) 'one job per pass by default'

  # ----- Second pass: test filters, repo, apk/abi, the phone, music, emulator and secrets gates, reply.
  $tb = @('kind: test', 'branch: claude/android-split', "commit: $sha", 'from: x')
  foreach ($f in @('companion::', 'crypto::tests::handshake_matches_the_protocol_vectors', 'wire::tests::chunk_matches_the_protocol_vector')) {
    $p = Parse ($tb + @("args: $f"))
    Check ($p.Ok -and $p.Request.args -eq $f -and $p.Request.repo -eq 'brim-src') "test filter '$f' parses (repo defaults to brim-src)"
  }
  foreach ($f in @('companion::; calc', '-companion', 'companion:: --nocapture', 'a/b', 'a.b', 'companion::$x')) { Rejects ($tb + @("args: $f")) "test filter '$f'" }

  # repo
  $ab = @('kind: test', 'branch: main', "commit: $sha", 'repo: brim-android', 'from: x')
  $p = Parse $ab
  Check ($p.Ok -and $p.Request.repo -eq 'brim-android' -and $p.Request.kind -eq 'test') 'brim-android test parses'
  $p = Parse ($base + @('repo: brim-src'))
  Check ($p.Ok -and $p.Request.repo -eq 'brim-src') 'repo: brim-src is accepted'
  foreach ($k in @('build', 'live', 'ask')) {
    $f = @("kind: $k", 'branch: main', "commit: $sha", 'repo: brim-android', 'from: x')
    if ($k -eq 'live') { $f += 'script: bench/live/x.ps1' }
    Rejects $f "brim-android with kind $k"
  }
  Rejects ($ab + @('args: companion::')) 'brim-android with a filter (no user-chosen gradle tasks)'
  foreach ($r in @('brim-android; calc', 'mehdiacho/brim-android', 'Brim-Src', 'brim', '../brim-src', 'brim-src brim-android')) { Rejects ($base + @("repo: $r")) "repo '$r'" }

  # apk and abi
  $ph = @('kind: live', 'branch: phase3', "commit: $sha", 'script: bench/live/notch-spike-test.ps1', 'args: -LockScreen -Accessibility', 'needs: phone', 'from: x')
  $p = Parse ($ph + @('apk: ci:claude/notch-spike'))
  Check ($p.Ok -and $p.Request.apk -eq 'ci:claude/notch-spike' -and $p.Request.abi -eq 'arm64-v8a' -and $p.Request.where -eq 'pc') 'phone apk parses, abi defaults to arm64-v8a, where pc'
  $p = Parse ($ph + @('apk: ci:main', 'abi: x86_64'))
  Check ($p.Ok -and $p.Request.abi -eq 'x86_64') 'explicit abi is kept'
  $em = @('kind: live', 'branch: phase3', "commit: $sha", 'script: bench/live/phone-test.ps1', 'needs: emulator', 'where: vm', 'from: x')
  $p = Parse ($em + @('apk: ci:main'))
  Check ($p.Ok -and $p.Request.abi -eq 'x86_64' -and $p.Request.where -eq 'pc') 'emulator apk defaults to x86_64 and runs from the PC, not the VM'
  $p = Parse ($em + @('apk: ci:main', 'abi: arm64-v8a'))
  Check ($p.Ok -and $p.Request.abi -eq 'arm64-v8a') 'emulator with an explicit arm64 abi'
  $p = Parse $em
  Check ($p.Ok -and $p.Request.apk -eq '' -and $p.Request.abi -eq '') 'emulator without an apk (the installed app)'
  Rejects ($liveBase + @('apk: ci:main')) 'apk without needs phone or emulator'
  Rejects ($liveBase + @('needs: music', 'apk: ci:main')) 'apk with needs music'
  Rejects ($tb + @('apk: ci:main')) 'apk on test'
  Rejects ($base + @('abi: x86_64')) 'abi on build'
  Rejects ($ph + @('abi: x86_64')) 'abi without an apk'
  foreach ($a in @('main', 'ci:', 'ci:../x', 'ci:a..b', 'ci:main; calc', 'ci:$(calc)', 'CI:main', 'ci:-x', 'ci:main.lock', 'gh:main', 'ci:a b', 'https://x/app.apk', 'ci:C:/x.apk')) { Rejects ($ph + @("apk: $a")) "apk '$a'" }
  foreach ($a in @('armeabi-v7a', 'x86', 'ARM64-V8A', 'arm64-v8a; calc', 'all')) { Rejects ($ph + @('apk: ci:main', "abi: $a")) "abi '$a'" }

  # needs: emulator and secrets
  Rejects (@('kind: build', 'branch: phase3', "commit: $sha", 'needs: emulator', 'from: x')) 'needs emulator on build'
  Rejects (@('kind: test', 'branch: phase3', "commit: $sha", 'needs: phone', 'from: x')) 'needs phone on test'
  $p = Parse ($ab + @('needs: secrets'))
  Check ($p.Ok -and $p.Request.needs -eq 'secrets') 'needs secrets on a brim-android test parses'
  $p = Parse ($base + @('needs: secrets'))
  Check ($p.Ok -and $p.Request.needs -eq 'secrets') 'needs secrets on build parses'
  $p = Parse ($liveBase + @('needs: secrets'))
  Check ($p.Ok -and $p.Request.needs -eq 'secrets' -and $p.Request.where -eq 'vm') 'needs secrets on live parses (and never runs)'
  Rejects ($liveBase + @('needs: secret')) 'needs secret (typo)'

  # Parameters the gateway owns, and their prefixes; longer names pass.
  $pn = @($ph | Where-Object { $_ -notlike 'args:*' })
  foreach ($a in @('-Apk x', '-apk x', '-Ap x', '-A x', '-Adb x', '-ad x', '-Serial x', '-S x', '-seria x', '-Ser:x', '-LockScreen -Apk')) { Rejects ($pn + @("args: $a")) "live args '$a' (gateway-owned parameter)" }
  foreach ($a in @('-LockScreen -Accessibility', '-Seconds 3', '-Scale 2', '-Address1 a', '-Apps 2', '-Serials 1')) { $p = Parse ($pn + @("args: $a")); Check ($p.Ok) "live args '$a' pass" }
  Rejects ($base + @('reply: 1234567')) 'reply with 7 digits'

  # A sub-job from the ask agent has no repo, apk or needs of its own.
  $sub = @{ kind = 'test'; branch = 'phase3'; commit = $sha; from = 'ask agent for #5'; needs = 'none' }
  Check ((Test-PcRequestFields $sub) -eq '' -and $sub.repo -eq 'brim-src' -and $sub.apk -eq '') 'sub-jobs default to brim-src'

  # Gates: secrets, phone, music/desktop-clear, emulator
  $sec = @{ kind = 'test'; where = ''; needs = 'secrets' }
  foreach ($o in @(@{ IdleMinutes = 99 }, @{ ForcePc = $true }, @{ Issue = 7; PhoneNamed = @(@{ Number = 7; Hash = (Get-PcRequestHash $sec) }); PcNamed = @(@{ Number = 7; Hash = (Get-PcRequestHash $sec) }); AdbPhone = 'p' }, @{ GateText = 'open'; IdleMinutes = 99 })) {
    $d = Get-PcGateDecision $sec (St $o)
    Check ($d.Action -eq 'needs-mehdi' -and $d.Key -eq 'secrets') "secrets never run ($(($o.Keys | Sort-Object) -join ','))"
  }
  $phone = @{ kind = 'live'; where = 'pc'; needs = 'phone' }
  # A gate line as the note gives it: the issue and the request's hash.
  function Named([int]$N, [hashtable]$R) { @{ Number = $N; Hash = (Get-PcRequestHash $R) } }
  $script:adbAsked = $false
  $d = Get-PcGateDecision $phone (St @{ Issue = 7; IdleMinutes = 99; GateText = 'open'; AdbPhone = { $script:adbAsked = $true; 'p' } })
  Check ($d.Action -eq 'needs-mehdi' -and $d.Key -eq "needs-$(Get-PcRequestHash $phone)" -and -not $script:adbAsked) 'phone: not named waits for Mehdi (idle and open gate are not enough; adb not asked)'
  $d = Get-PcGateDecision $phone (St @{ Issue = 7; PcNamed = @(Named 7 $phone); AdbPhone = 'p' })
  Check ($d.Action -eq 'needs-mehdi') 'phone: named in pc-gate.txt is not phone-gate.txt'
  $d = Get-PcGateDecision $phone (St @{ Issue = 7; PhoneNamed = @((Named 70 $phone), (Named 8 $phone)); AdbPhone = 'p' })
  Check ($d.Action -eq 'needs-mehdi') 'phone: another issue named does not open it'
  $d = Get-PcGateDecision $phone (St @{ Issue = 7; PhoneNamed = @(Named 7 $phone); AdbPhone = 'adb-XYZ' })
  Check ($d.Action -eq 'run' -and $d.Where -eq 'pc' -and $d.Opened -eq 'phone-gate') 'phone: named and a phone on adb runs, opened by phone-gate'
  $d = Get-PcGateDecision $phone (St @{ Issue = 7; PhoneNamed = @(Named 7 $phone); AdbPhone = { 'adb-XYZ' }; Locked = $true })
  Check ($d.Action -eq 'run') 'phone: adb check may be a scriptblock; a locked PC does not stop a phone job'
  $d = Get-PcGateDecision $phone (St @{ Issue = 7; PhoneNamed = @(Named 7 $phone); AdbPhone = '' })
  Check ($d.Action -eq 'wait' -and $d.Key -eq 'phone-device') 'phone: named but no phone on adb waits'
  $d = Get-PcGateDecision $phone (St @{ ForcePc = $true; AdbPhone = '' })
  Check ($d.Action -eq 'wait' -and $d.Key -eq 'phone-device') 'phone: -RunNeedsMehdi still needs the phone on adb'
  $d = Get-PcGateDecision $phone (St @{ ForcePc = $true; AdbPhone = 'p' })
  Check ($d.Action -eq 'run' -and $d.Opened -eq 'force') 'phone: -RunNeedsMehdi with the phone runs'
  $d = Get-PcGateDecision $phone (St @{ Issue = 7; PhoneNamed = @(Named 7 $phone); AdbPhone = 'p'; Counts = @{ date = '2026-10-31'; total = 30; ask = 0 } })
  Check ($d.Action -eq 'wait' -and $d.Key -like 'rate-*') 'phone: the daily limit still applies when named'
  $d = Get-PcGateDecision $phone (St @{ Issue = 7; PhoneNamed = @(Named 7 $phone); AdbPhone = 'p'; Paused = $true })
  Check ($d.Action -eq 'paused') 'phone: paused wins over a named issue'
  # The line approves the request the note described, not the issue number.
  $d = Get-PcGateDecision $phone (St @{ Issue = 7; PhoneNamed = @(@{ Number = 7; Hash = '' }); AdbPhone = 'p' })
  Check ($d.Action -eq 'needs-mehdi' -and $d.Reason -match 'not as') 'phone: a line with no hash opens nothing'
  $edited = $phone.Clone(); $edited.script = 'bench/live/other.ps1'
  $d = Get-PcGateDecision $edited (St @{ Issue = 7; PhoneNamed = @(Named 7 $phone); AdbPhone = 'p' })
  Check ($d.Action -eq 'needs-mehdi' -and $d.Key -eq "needs-$(Get-PcRequestHash $edited)" -and $d.Key -ne "needs-$(Get-PcRequestHash $phone)") 'phone: an edited request is not opened by the old line, and gets a new note key'
  foreach ($k in @('script', 'args', 'commit', 'apk', 'branch')) {
    $e2 = $phone.Clone(); $e2[$k] = 'x'
    Check ((Get-PcRequestHash $e2) -ne (Get-PcRequestHash $phone)) "request hash covers $k"
  }
  Check ((Get-PcRequestHash $phone) -cmatch '^[0-9a-f]{10}$' -and (Get-PcRequestHash $phone.Clone()) -eq (Get-PcRequestHash $phone)) 'request hash: 10 hex, stable'
  foreach ($nd in @('music', 'desktop-clear')) {
    $mu = @{ kind = 'live'; where = 'pc'; needs = $nd }
    $d = Get-PcGateDecision $mu (St @{ Issue = 9; IdleMinutes = 99; GateText = 'open' })
    Check ($d.Action -eq 'needs-mehdi') "${nd}: idle and gate open are not enough without naming it"
    $d = Get-PcGateDecision $mu (St @{ Issue = 9; PcNamed = @(Named 9 $mu); IdleMinutes = 0 })
    Check ($d.Action -eq 'run' -and $d.Where -eq 'pc' -and $d.Opened -eq 'pc-gate') "${nd}: named in pc-gate.txt runs, however busy the PC"
    $d = Get-PcGateDecision $mu (St @{ Issue = 9; PcNamed = @(Named 9 $mu); Locked = $true })
    Check ($d.Action -eq 'wait' -and $d.Key -eq 'pc-locked') "${nd}: named but the PC is locked waits"
    $d = Get-PcGateDecision $mu (St @{ Issue = 9; PhoneNamed = @(Named 9 $mu) })
    Check ($d.Action -eq 'needs-mehdi') "${nd}: named in phone-gate.txt is not pc-gate.txt"
  }
  $emu = @{ kind = 'live'; where = 'pc'; needs = 'emulator' }
  $d = Get-PcGateDecision $emu (St @{ IdleMinutes = 30; EmulatorReady = $true })
  Check ($d.Action -eq 'run' -and $d.Where -eq 'pc' -and $d.Opened -eq '') 'emulator: auto-runs with no one named, when the PC gate is open'
  $d = Get-PcGateDecision $emu (St @{ IdleMinutes = 30; EmulatorReady = { $false } })
  Check ($d.Action -eq 'wait' -and $d.Key -eq 'emulator') 'emulator: down means wait'
  $d = Get-PcGateDecision $emu (St @{ IdleMinutes = 0; EmulatorReady = $true })
  Check ($d.Action -eq 'wait' -and $d.Key -eq 'pc') 'emulator: still keeps to the PC idle rule (a test Brim replaces Mehdi''s)'
  $script:emuAsked = $false
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 30; EmulatorReady = { $script:emuAsked = $true; $false } })
  Check ($d.Action -eq 'run' -and -not $script:emuAsked) 'emulator is only probed for emulator jobs'
  $d = Get-PcGateDecision $build (St @{})
  Check ($d.ContainsKey('Opened') -and $d.Opened -eq '') 'decisions always carry Opened'

  # Gate files: open, issue numbers, and consuming a line.
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 0; GateText = "#97`r`nopen`r`n" })
  Check ($d.Action -eq 'run') 'pc gate: an open line among issue lines opens it'
  $d = Get-PcGateDecision $live (St @{ IdleMinutes = 0; GateText = "97" })
  Check ($d.Action -eq 'wait') 'pc gate: naming an issue does not open the gate for every job'
  $gi = @(Get-PcGateIssues "open`r`n#97`n 12 `nfoo 3`n#x`n1234567`n# 5`n40 ABCDEF1234`n41 nothex")
  Check (($gi -join ',') -eq '97,12,40') "gate file issues: 97, 12 and 40 (got $($gi -join ','))"
  $ge = @(Get-PcGateEntries "40 ABCDEF1234`n#41`t0123456789`n97")
  Check ($ge.Count -eq 3 -and $ge[0].Hash -eq 'abcdef1234' -and $ge[1].Number -eq 41 -and $ge[1].Hash -eq '0123456789' -and $ge[2].Hash -eq '') 'gate file entries: number and hash (lower-cased), or no hash'
  Check ((Test-PcGateNamed $ge 40 'abcdef1234') -eq 'ok' -and (Test-PcGateNamed $ge 40 'ffffffffff') -eq 'stale' -and (Test-PcGateNamed $ge 97 'abcdef1234') -eq 'stale' -and (Test-PcGateNamed $ge 5 'abcdef1234') -eq '') 'gate named: ok, stale (other or no hash), not named'
  Check ((Remove-PcGateIssueText "40 abcdef1234`nopen`n400 abcdef1234" 40) -eq "open`r`n400 abcdef1234") 'gate file: consuming a hashed line'
  Check (@(Get-PcGateIssues '').Count -eq 0) 'gate file issues: empty file'
  Check ((Remove-PcGateIssueText "open`n#97`n12" 97) -eq "open`r`n12") 'gate file: consuming #97 keeps the other lines'
  Check ((Remove-PcGateIssueText "#970`n97" 97) -eq '#970') 'gate file: consuming 97 leaves 970'
  Check ((Remove-PcGateIssueText "12" 12) -eq '') 'gate file: consuming the last line leaves nothing'
  $tmp2 = Join-Path ([IO.Path]::GetTempPath()) ('pcgw-selftest2-' + $PID)
  $oldRoot = $script:PcCfg.Root
  try {
    $script:PcCfg.Root = $tmp2
    New-Item -ItemType Directory $tmp2 -Force | Out-Null
    Check ((Read-PcGateFile 'phone-gate.txt') -eq '') 'gate file: missing reads as empty'
    "#5 abcdef0123`r`n#6" | Set-Content (Join-Path $tmp2 'phone-gate.txt') -Encoding ASCII
    $gone = @(Remove-PcGateLine 'phone-gate.txt' 5)
    Check ((Read-PcGateFile 'phone-gate.txt').Trim() -eq '#6' -and ($gone -join '|') -eq '#5 abcdef0123') 'gate file: the started issue''s line is removed and returned'
    $gone = @(Remove-PcGateLine 'phone-gate.txt' 6)
    Check (-not (Test-Path (Join-Path $tmp2 'phone-gate.txt')) -and $gone.Count -eq 1) 'gate file: removed once empty'
    Check (@(Remove-PcGateLine 'phone-gate.txt' 6).Count -eq 0) 'gate file: nothing to remove from a missing file'
    "open" | Set-Content (Join-Path $tmp2 'pc-gate.txt') -Encoding ASCII
    Check (@(Remove-PcGateLine 'pc-gate.txt' 5).Count -eq 0) 'gate file: no line for the issue, nothing returned'
    Check ((Read-PcGateFile 'pc-gate.txt').Trim() -eq 'open') 'gate file: open survives consuming another line'
    # A job consumes the issue's lines in both files, whatever opened it; a requeue puts them back.
    "12 abcdef0123`r`nopen" | Set-Content (Join-Path $tmp2 'pc-gate.txt') -Encoding ASCII
    "12`r`n13 0123456789" | Set-Content (Join-Path $tmp2 'phone-gate.txt') -Encoding ASCII
    $taken = Remove-PcGateLines 12
    Check ((@($taken['pc-gate.txt']) -join '|') -eq '12 abcdef0123' -and (@($taken['phone-gate.txt']) -join '|') -eq '12' -and (Read-PcGateFile 'pc-gate.txt').Trim() -eq 'open' -and (Read-PcGateFile 'phone-gate.txt').Trim() -eq '13 0123456789') 'gate files: a starting job uses up its lines in both files'
    $back = ($taken | ConvertTo-Json -Depth 4) | ConvertFrom-Json
    foreach ($pp in $back.PSObject.Properties) { Add-PcGateLines $pp.Name @($pp.Value | ForEach-Object { "$_" }) }
    $e1 = @(Get-PcGateEntries (Read-PcGateFile 'pc-gate.txt')); $e2 = @(Get-PcGateEntries (Read-PcGateFile 'phone-gate.txt'))
    Check (($e1 | Where-Object { $_.Number -eq 12 -and $_.Hash -eq 'abcdef0123' }) -and ($e2 | Where-Object { $_.Number -eq 12 }) -and ($e2 | Where-Object { $_.Number -eq 13 }) -and (Read-PcGateFile 'pc-gate.txt') -match '(?m)^open') 'gate files: a requeue puts the lines back through request.json'
    Remove-Item (Join-Path $tmp2 'phone-gate.txt')
    Add-PcGateLines 'phone-gate.txt' @('44 0123456789')
    Check ((Read-PcGateFile 'phone-gate.txt').Trim() -eq '44 0123456789') 'gate files: put back into a file that was deleted'
    # Windows PowerShell's `echo 97 > phone-gate.txt` writes UTF-16 with a BOM; UTF-8 with a BOM too.
    foreach ($enc in @('Unicode', 'UTF8')) {
      "97 abcdef0123`r`n12" | Out-File (Join-Path $tmp2 'phone-gate.txt') -Encoding $enc
      $e = @(Get-PcGateEntries (Read-PcGateFile 'phone-gate.txt'))
      Check ($e.Count -eq 2 -and $e[0].Number -eq 97 -and $e[0].Hash -eq 'abcdef0123' -and $e[1].Number -eq 12) "gate file: $enc with a BOM reads"
      Check ((@(Remove-PcGateLine 'phone-gate.txt' 97) -join '') -eq '97 abcdef0123' -and (Read-PcGateFile 'phone-gate.txt').Trim() -eq '12') "gate file: $enc line consumed"
    }
  } finally {
    $script:PcCfg.Root = $oldRoot
    Remove-Item $tmp2 -Recurse -Force -ErrorAction SilentlyContinue
  }

  # adb devices: which line is the phone
  $out = "* daemon not running; starting now at tcp:5037`n* daemon started successfully`nList of devices attached`n$($script:PcCfg.EmuSerial)`tdevice`nadb-ABC123-xyz._adb-tls-connect._tcp`tdevice`n`n"
  Check ((Select-PcPhoneSerial @(ConvertFrom-PcAdbDevices $out)) -eq 'adb-ABC123-xyz._adb-tls-connect._tcp') 'adb: the phone is picked, not the emulator'
  Check ((Select-PcPhoneSerial @(ConvertFrom-PcAdbDevices "List of devices attached`n$($script:PcCfg.EmuSerial)`tdevice`nemulator-5554`tdevice")) -eq '') 'adb: emulators only means no phone'
  Check ((Select-PcPhoneSerial @(ConvertFrom-PcAdbDevices "List of devices attached`n192.168.0.4:41234`tunauthorized")) -eq '') 'adb: an unauthorized phone is no phone'
  Check ((Select-PcPhoneSerial @(ConvertFrom-PcAdbDevices "List of devices attached`na`tdevice`nb`tdevice")) -eq '') 'adb: two phones means none (never guess)'
  Check ((Select-PcPhoneSerial @(ConvertFrom-PcAdbDevices '')) -eq '') 'adb: no output means no phone'

  # A live script's parameters and PowerShell version, read without running it.
  $sdir = Join-Path ([IO.Path]::GetTempPath()) ('pcgw-scripts-' + $PID)
  New-Item -ItemType Directory $sdir -Force | Out-Null
  try {
    $s1 = Join-Path $sdir 'spike.ps1'
    "param([string]`$Adb, [string]`$Apk, [string]`$Serial, [switch]`$LockScreen)`r`nif (`$PSVersionTable.PSVersion.Major -lt 7) { throw 'needs 7' }`r`n'ran' | Set-Content x.txt" | Set-Content $s1 -Encoding ASCII
    $i = Get-PcScriptInfo $s1
    Check ($i.Ok -and $i.Params -contains 'Apk' -and $i.Params -contains 'Serial' -and $i.Params -notcontains 'Exe' -and $i.NeedsPwsh7) 'script info: -Apk/-Serial, no -Exe, needs pwsh 7'
    Check (-not (Test-Path (Join-Path $sdir 'x.txt')) -and -not (Test-Path (Join-Path (Get-Location) 'x.txt'))) 'script info does not run the script'
    $s2 = Join-Path $sdir 'plain.ps1'
    "param([string]`$Exe = 'C:\x\brim.exe', [int[]]`$Pages)`r`n'x'" | Set-Content $s2 -Encoding ASCII
    $i = Get-PcScriptInfo $s2
    Check ($i.Ok -and $i.Params -contains 'Exe' -and -not $i.NeedsPwsh7) 'script info: -Exe, Windows PowerShell'
    $s3 = Join-Path $sdir 'req.ps1'
    "#Requires -Version 7`r`nparam([string]`$Exe)" | Set-Content $s3 -Encoding ASCII
    Check ((Get-PcScriptInfo $s3).NeedsPwsh7) 'script info: #Requires -Version 7'
    $s4 = Join-Path $sdir 'noparam.ps1'
    "'hello'" | Set-Content $s4 -Encoding ASCII
    $i = Get-PcScriptInfo $s4
    Check ($i.Ok -and @($i.Params).Count -eq 0) 'script info: no param block'
  } finally { Remove-Item $sdir -Recurse -Force -ErrorAction SilentlyContinue }

  # The CI APK: right run, right artifact, right file, values as separate arguments.
  & {
    $script:ghCalls = @()
    $script:runJson = '[{"databaseId":41185276665,"headSha":"0123456789abcdef0123456789abcdef01234567"}]'
    $script:files = @('debug/app-arm64-v8a-debug.apk', 'debug/app-x86_64-debug.apk', 'debug/app-universal-debug.apk')
    function Invoke-PcGh([string[]]$GhArgs, [switch]$AllowFail, [double]$TimeoutMinutes = 3) {
      $script:ghCalls += , @($GhArgs)
      if ($GhArgs[0] -eq 'run' -and $GhArgs[1] -eq 'list') { return [pscustomobject]@{ ExitCode = 0; TimedOut = $false; StdOut = $script:runJson; StdErr = '' } }
      $dir = $GhArgs[[array]::IndexOf($GhArgs, '--dir') + 1]
      foreach ($f in $script:files) { $p = Join-Path $dir $f; New-Item -ItemType Directory (Split-Path $p) -Force | Out-Null; 'x' | Set-Content $p }
      [pscustomobject]@{ ExitCode = 0; TimedOut = $false; StdOut = ''; StdErr = '' }
    }
    $dest = Join-Path ([IO.Path]::GetTempPath()) ('pcgw-apk-' + $PID)
    try {
      $a = Get-PcCiApk 'claude/notch-spike' 'x86_64' $dest
      Check ($a.Name -eq 'app-x86_64-debug.apk' -and $a.Path.StartsWith($dest) -and $a.RunId -eq '41185276665') 'ci apk: the x86_64 file of the newest green run'
      $l = $script:ghCalls[0]; $dl = $script:ghCalls[1]
      Check (($l -join ' ') -eq "run list --repo mehdiacho/brim-android --workflow ci.yml --branch claude/notch-spike --status success --limit 1 --json databaseId,headSha") 'ci apk: run list asks for the newest successful CI run of the branch'
      Check (($dl -join ' ') -eq "run download 41185276665 --repo mehdiacho/brim-android --name debug-apks --dir $dest") 'ci apk: downloads the debug-apks artifact into the job folder'
      $a = Get-PcCiApk 'main' 'arm64-v8a' $dest
      Check ($a.Name -eq 'app-arm64-v8a-debug.apk' -and @(Get-ChildItem $dest -Recurse -File).Count -eq 3) 'ci apk: arm64, and the folder is emptied first'
      $script:files = @('debug/app-universal-debug.apk')
      $threw = ''; try { Get-PcCiApk 'main' 'arm64-v8a' $dest | Out-Null } catch { $threw = $_.Exception.Message }
      Check ($threw -match 'app-universal-debug\.apk') 'ci apk: a missing abi says what the artifact holds'
      $script:runJson = '[]'
      $threw = ''; try { Get-PcCiApk 'main' 'arm64-v8a' $dest | Out-Null } catch { $threw = $_.Exception.Message }
      Check ($threw -match 'no successful CI run') 'ci apk: no green run is an error'
      $script:runJson = '[{"databaseId":"1; calc","headSha":"x"}]'
      $threw = ''; try { Get-PcCiApk 'main' 'arm64-v8a' $dest | Out-Null } catch { $threw = $_.Exception.Message }
      Check ($threw -match 'not a number') 'ci apk: a run id that is not a number is refused'
      $script:ghCalls = @()
      $threw = ''; try { Get-PcCiApk 'main; calc' 'arm64-v8a' $dest | Out-Null } catch { $threw = $_.Exception.Message }
      Check ($threw -and $script:ghCalls.Count -eq 0) 'ci apk: a bad branch never reaches gh'
      $threw = ''; try { Get-PcCiApk 'main' 'mips' $dest | Out-Null } catch { $threw = $_.Exception.Message }
      Check ($threw -and $script:ghCalls.Count -eq 0) 'ci apk: a bad abi never reaches gh'
    } finally { Remove-Item $dest -Recurse -Force -ErrorAction SilentlyContinue }
  }

  # reply: the result goes to the named issue too, once, only when it's open and not feedback.
  & {
    $script:posts = @(); $script:view = ''; $script:existing = @(); $script:views = 0
    $script:ghFail = $false
    function Invoke-PcGh([string[]]$GhArgs, [switch]$AllowFail, [double]$TimeoutMinutes = 3) {
      $script:views++
      if ($script:ghFail) { throw 'gh issue view failed (exit 1): Could not resolve to an issue or pull request' }
      [pscustomobject]@{ ExitCode = 0; TimedOut = $false; StdOut = $script:view; StdErr = '' }
    }
    function Get-PcComments([int]$Number) { $script:existing }
    function Add-PcComment([int]$Number, [string]$Body) { $script:posts += , @($Number, $Body) }
    $rq = @{ kind = 'test'; reply = '82' }
    $script:view = '{"number":82,"title":"t","body":"b","state":"OPEN","labels":[{"name":"enhancement"}],"url":"https://github.com/mehdiacho/brim-src/issues/82"}'
    Send-PcReplyLink $rq 97 'pass' 'RESULT BODY'
    Check ($script:posts.Count -eq 1 -and $script:posts[0][0] -eq 82 -and $script:posts[0][1].StartsWith('<!-- pc-reply v1 from=97 status=pass -->') -and $script:posts[0][1] -match '/issues/97' -and $script:posts[0][1] -match 'RESULT BODY') 'reply: the result is posted on the open reply issue with a link back'
    Check ($script:posts[0][1] -notmatch '<!-- pc-result') 'reply: the copy carries no pc-result marker'
    $script:existing = @([pscustomobject]@{ body = '<!-- pc-reply v1 from=97 status=pass -->x' })
    Send-PcReplyLink $rq 97 'pass' 'again'
    Check ($script:posts.Count -eq 1) 'reply: not posted twice (repair)'
    $script:existing = @()
    $script:view = '{"number":82,"title":"t","body":"b","state":"CLOSED","labels":[],"url":"https://github.com/mehdiacho/brim-src/issues/82"}'
    Send-PcReplyLink $rq 97 'pass' 'x'
    Check ($script:posts.Count -eq 1) 'reply: a closed issue gets nothing'
    $script:view = '{"number":82,"title":"t","body":"b","state":"OPEN","labels":[{"name":"feedback"}],"url":"https://github.com/mehdiacho/brim-src/issues/82"}'
    Send-PcReplyLink $rq 97 'pass' 'x'
    Check ($script:posts.Count -eq 1) 'reply: a feedback issue gets nothing'
    $script:view = '{"number":82,"title":"t","body":"x\n_Sent from the feedback box in Brim._","state":"OPEN","labels":[],"url":"https://github.com/mehdiacho/brim-src/issues/82"}'
    Send-PcReplyLink $rq 97 'pass' 'x'
    Check ($script:posts.Count -eq 1) 'reply: a feedback-box body gets nothing'
    $script:view = '{"number":82,"title":"t","body":"b","state":"OPEN","labels":[],"url":"https://github.com/mehdiacho/brim-src/pull/82"}'
    Send-PcReplyLink $rq 97 'pass' 'x'
    Check ($script:posts.Count -eq 1) 'reply: an open pull request gets nothing'
    $script:ghFail = $true
    Send-PcReplyLink $rq 97 'pass' 'x'
    Check ($script:posts.Count -eq 1) 'reply: a number that is no issue gets nothing (and no error)'
    $script:ghFail = $false
    $script:views = 0
    Send-PcReplyLink @{ kind = 'test'; reply = '97' } 97 'pass' 'x'
    Send-PcReplyLink @{ kind = 'test'; reply = '' } 97 'pass' 'x'
    Send-PcReplyLink @{ kind = 'test'; reply = '8; calc' } 97 'pass' 'x'
    Send-PcReplyLink @{ kind = 'test'; reply = '0' } 97 'pass' 'x'
    Check ($script:posts.Count -eq 1 -and $script:views -eq 0) 'reply: itself, empty, not a number or 0 never reach GitHub'
  }

  # The needs-Mehdi comments.
  $p = Parse ($ph + @('apk: ci:claude/notch-spike'))
  $t = Format-PcNeedsNote $p.Request 77 'needs'
  Check ($t -match 'app-arm64-v8a-debug\.apk' -and $t -match 'claude/notch-spike' -and $t -match 'notch-spike-test\.ps1' -and $t -match '-LockScreen -Accessibility' -and $t -match 'phone-gate\.txt' -and $t.Contains("``77 $(Get-PcRequestHash $p.Request)``")) 'phone note says what it will do to the phone and how to open it'
  $t = Format-PcNeedsNote @{ needs = 'secrets' } 85 'secrets'
  Check ($t -match 'ba220b5d' -and $t -match 'never') 'secrets note points to the coordinator'
  $t = Format-PcNeedsNote @{ needs = 'music' } 9 'needs'
  Check ($t -match 'pc-gate\.txt' -and $t -match 'RunNeedsMehdi 9') 'music note names pc-gate.txt'

  # Paths and the job runner, read as text: fixed gradle command, env-var values, emulator safety.
  Check ((Get-PcWtPath 'current' 'brim-android').StartsWith($script:PcCfg.AndroidRoot) -and (Get-PcClonePath 'brim-android') -ne (Get-PcClonePath)) 'brim-android has its own clone and worktrees'
  Check (-not (Get-PcWtPath 'current' 'brim-android').StartsWith($script:PcCfg.AskWt, [StringComparison]::OrdinalIgnoreCase)) 'brim-android worktree is outside the ask checkout'
  Check ($jobText -match [regex]::Escape("@('/d', '/c', 'gradlew.bat', '--no-daemon', '--console=plain', '-Pkotlin.compiler.execution.strategy=in-process', 'testDebugUnitTest')")) 'gradle runs one fixed command, with no Kotlin daemon either'
  Check ($jobText -match [regex]::Escape("`$tail += ' -Apk `$env:PCGW_APK'") -and $jobText -match [regex]::Escape("`$tail += ' -Serial `$env:PCGW_SERIAL'")) 'apk and serial reach the script through environment variables'
  Check ($jobText -match 'ANDROID_SERIAL = \$serial') 'adb calls without -s go to the chosen device'
  Check ($jobText -match "needs -eq 'emulator' -and \`$takes -notcontains 'Serial'") 'an emulator job refuses a script that cannot be pointed at the emulator'
  Check ($jobText -match "needs -eq 'secrets'\) \{ throw") 'job.ps1 refuses needs: secrets itself'

  # ----- Third pass: positional args, adb scripts, devices, gate lines across a job, trust, limits.
  # Values only by name: a positional value could bind to -Adb, -Apk or -Serial.
  $spikeP = @(@{ Name = 'Adb'; Switch = $false }, @{ Name = 'Apk'; Switch = $false }, @{ Name = 'Serial'; Switch = $false }, @{ Name = 'LockScreen'; Switch = $true }, @{ Name = 'Accessibility'; Switch = $true })
  $plainP = @(@{ Name = 'Exe'; Switch = $false }, @{ Name = 'Pages'; Switch = $false }, @{ Name = 'Baseline'; Switch = $true }, @{ Name = 'Seconds'; Switch = $false })
  Check ((Test-PcLiveArgBinding 'mytool.exe x.apk 192.168.0.9:5555' $spikeP) -match 'position') 'arg binding: bare values (positional -Adb -Apk -Serial) refused'
  Check ((Test-PcLiveArgBinding '-LockScreen x.apk' $spikeP) -match 'position') 'arg binding: a value after a switch would bind by position; refused'
  Check ((Test-PcLiveArgBinding '-LockScreen -Accessibility' $spikeP) -eq '') 'arg binding: switches pass'
  Check ((Test-PcLiveArgBinding '-Lock -Acc' $spikeP) -eq '') 'arg binding: switch prefixes pass'
  Check ((Test-PcLiveArgBinding '-Pages 0,2 -Baseline' $plainP) -eq '') 'arg binding: a value and a comma list pass'
  Check ((Test-PcLiveArgBinding '-Pages 1..3 -Seconds 5' $plainP) -eq '') 'arg binding: a range passes'
  Check ((Test-PcLiveArgBinding '-Pages:3' $plainP) -eq '') 'arg binding: -Name:value passes'
  Check ((Test-PcLiveArgBinding '-Pages 0 2' $plainP) -match 'position') 'arg binding: a second value with no comma refused'
  Check ((Test-PcLiveArgBinding '-Baseline 3' $plainP) -match 'position') 'arg binding: a switch takes no value'
  Check ((Test-PcLiveArgBinding '-Nope 1' $plainP) -match 'no parameter') 'arg binding: an unknown parameter refused'
  Check ((Test-PcLiveArgBinding '-Se 1' (@($plainP) + @(@{ Name = 'Serial'; Switch = $false }))) -match 'could be') 'arg binding: an ambiguous prefix refused'
  Check ((Test-PcLiveArgBinding '-Ex x' $plainP) -match 'gateway passes') 'arg binding: a prefix of a gateway-owned parameter refused'
  Check ((Test-PcLiveArgBinding '' $spikeP) -eq '') 'arg binding: no args pass'
  Rejects ($lb + @('args: mytool.exe x.apk 192.168.0.9:5555')) 'live args that start with a bare value'
  $p = Parse ($lb + @('args: -Pages 0,2'))
  Check ($p.Ok) 'live args starting with -Name pass'

  # A script that uses adb (or takes -Adb/-Apk/-Serial) is known, and its switches are told apart.
  $sdir = Join-Path ([IO.Path]::GetTempPath()) ('pcgw-scripts3-' + $PID)
  New-Item -ItemType Directory $sdir -Force | Out-Null
  try {
    $s1 = Join-Path $sdir 'phoneish.ps1'
    "param([string]`$Exe, [switch]`$Fast)`r`n& adb shell input tap 1 1" | Set-Content $s1 -Encoding ASCII
    $i = Get-PcScriptInfo $s1
    Check ($i.UsesAdb -and @($i.ParamInfo | Where-Object { $_.Name -eq 'Fast' -and $_.Switch }).Count -eq 1 -and @($i.ParamInfo | Where-Object { $_.Name -eq 'Exe' -and -not $_.Switch }).Count -eq 1) 'script info: adb use found; switch and value parameters told apart'
    $s2 = Join-Path $sdir 'serialonly.ps1'
    "param([string]`$Serial)`r`n'x'" | Set-Content $s2 -Encoding ASCII
    Check ((Get-PcScriptInfo $s2).UsesAdb) 'script info: a -Serial parameter counts as adb use'
    $s3 = Join-Path $sdir 'tabs.ps1'
    "param([string]`$Exe, [int[]]`$Pages)`r`n# loads a badge`r`n'x'" | Set-Content $s3 -Encoding ASCII
    Check (-not (Get-PcScriptInfo $s3).UsesAdb) 'script info: an ordinary script does not use adb'
  } finally { Remove-Item $sdir -Recurse -Force -ErrorAction SilentlyContinue }
  Check ($jobText -match [regex]::Escape("if (`$info.UsesAdb -and @('phone', 'emulator') -notcontains `$Req.needs)")) 'job: an adb script needs needs phone or emulator (sub-jobs included)'
  Check ($jobText -match [regex]::Escape('$envs.ANDROID_SERIAL = $script:PcCfg.NoAdbSerial')) 'job: a live run with no device gets an ANDROID_SERIAL that matches nothing'
  Check (@([regex]::Matches($jobText, 'ANDROID_SERIAL = \$script:PcCfg\.NoAdbSerial')).Count -ge 2) 'job: cargo and gradle get it too'
  Check ($jobText.IndexOf('$plan = Get-PcLivePlan') -gt 0 -and $jobText.IndexOf('$plan = Get-PcLivePlan') -lt $jobText.IndexOf('$c = Invoke-PcCargo')) 'job: the live checks run before the build'
  Check ($jobText -match 'Test-PcLiveArgBinding \$Req\.args \$info\.ParamInfo') 'job: args are checked against the script''s parameters'

  # One phone listed twice by wireless debugging is one phone; two phones are still none.
  $two = "List of devices attached`nadb-ABC123-xyz._adb-tls-connect._tcp`tdevice`n192.168.0.9:41234`tdevice"
  Check ((Select-PcPhoneSerial @(ConvertFrom-PcAdbDevices $two) { param($s) 'ABC123' }) -eq '192.168.0.9:41234') 'adb: one phone under two names counts as one'
  Check ((Select-PcPhoneSerial @(ConvertFrom-PcAdbDevices $two) { param($s) if ($s -like 'adb-*') { 'ABC123' } else { 'DEF456' } }) -eq '') 'adb: two different phones means none'
  Check ((Select-PcPhoneSerial @(ConvertFrom-PcAdbDevices $two) { param($s) '' }) -eq '') 'adb: a serial number that can''t be read means none'
  Check ((Select-PcPhoneSerial @(ConvertFrom-PcAdbDevices $two)) -eq '') 'adb: without the serial lookup, two entries mean none'

  # Gradle's JUnit reports.
  $jdir = Join-Path ([IO.Path]::GetTempPath()) ('pcgw-junit-' + $PID)
  try {
    $rd = Join-Path $jdir 'app\build\test-results\testDebugUnitTest'
    New-Item -ItemType Directory $rd -Force | Out-Null
    '<testsuite><testcase classname="a.B" name="ok1"/><testcase classname="a.B" name="bad"><failure message="x"/></testcase><testcase classname="a.C" name="sk"><skipped/></testcase></testsuite>' | Set-Content (Join-Path $rd 'TEST-a.B.xml') -Encoding UTF8
    'not xml <' | Set-Content (Join-Path $rd 'TEST-broken.xml') -Encoding UTF8
    $od = Join-Path $jdir 'app\build\test-results\testReleaseUnitTest'
    New-Item -ItemType Directory $od -Force | Out-Null
    '<testsuite><testcase classname="z" name="other"/></testsuite>' | Set-Content (Join-Path $od 'TEST-z.xml') -Encoding UTF8
    $j = Read-PcJUnitResults $jdir
    Check ($j.N -eq 3 -and $j.Fail -eq 1 -and $j.Skip -eq 1 -and ($j.Failed -join '') -eq 'a.B.bad' -and $j.All -contains 'ok      a.B.ok1') "junit: counts, failures, only testDebugUnitTest, a broken report skipped (got $($j.N)/$($j.Fail)/$($j.Skip))"
    $j = Read-PcJUnitResults (Join-Path $jdir 'nothing')
    Check ($j.N -eq 0) 'junit: no reports gives nothing (the job reports "no test results")'
  } finally { Remove-Item $jdir -Recurse -Force -ErrorAction SilentlyContinue }

  # Start-PcJob and Publish-PcJob: a gate-opened job is forced past the idle rule, uses up its gate
  # lines in both files whatever opened it, and a requeue puts them back (and the slot, if nothing
  # was built).
  $tmp3 = Join-Path ([IO.Path]::GetTempPath()) ('pcgw-selftest3-' + $PID)
  $oldRoot = $script:PcCfg.Root
  try {
    $script:PcCfg.Root = $tmp3
    New-Item -ItemType Directory (Join-Path $tmp3 'state'), (Join-Path $tmp3 'jobs') -Force | Out-Null
    & {
      $script:labels = @(); $script:published = @(); $script:notes = @(); $script:status = 'requeue'; $script:reason = 'device'
      function Set-PcLabels([int]$Number, [string[]]$Add = @(), [string[]]$Remove = @()) { $script:labels += , @($Add) }
      function Add-PcNoteOnce([int]$Number, [string]$Key, [string]$Body) { $script:notes += $Key; $true }
      function Invoke-PcProcess {
        param([string]$File, [string[]]$ArgumentList, [double]$TimeoutMinutes, [string]$LogPath)
        $dir = $ArgumentList[[array]::IndexOf($ArgumentList, '-JobDir') + 1]
        $script:seenJob = Get-Content (Join-Path $dir 'request.json') -Raw | ConvertFrom-Json
        $script:linesAtRun = (Read-PcGateFile 'phone-gate.txt') + '|' + (Read-PcGateFile 'pc-gate.txt')
        (@{ status = $script:status; lines = @('**Live (PC):** x'); answer = ''; requeueReason = $script:reason } | ConvertTo-Json) | Set-Content (Join-Path $dir 'result.json') -Encoding UTF8
        [pscustomobject]@{ ExitCode = 0; TimedOut = $false; StdOut = ''; StdErr = '' }
      }
      $rq = @{ kind = 'live'; repo = 'brim-src'; branch = 'phase3'; commit = $sha; needs = 'phone'; script = 'bench/live/x.ps1'; from = 'x'; reply = '' }
      "31 abcdef0123`r`n32 0123456789" | Set-Content (Join-Path $tmp3 'phone-gate.txt') -Encoding ASCII
      "31`r`nopen" | Set-Content (Join-Path $tmp3 'pc-gate.txt') -Encoding ASCII
      Start-PcJob @{ number = 31 } $rq '' 'pc' $false 'phone-gate'
      Check ($script:seenJob.forcePc -eq $true) 'start: a gate-opened job runs as forced (not held by the idle rule)'
      Check ($script:linesAtRun -notmatch '(?m)^31' -and $script:linesAtRun -match '32 0123456789' -and $script:linesAtRun -match 'open') "start: the issue's lines in both files are used up before it runs (got $($script:linesAtRun -replace "`r?`n", ' '))"
      $e = @(Get-PcGateEntries (Read-PcGateFile 'phone-gate.txt'))
      Check (@($e | Where-Object { $_.Number -eq 31 -and $_.Hash -eq 'abcdef0123' }).Count -eq 1 -and @(Get-PcGateIssues (Read-PcGateFile 'pc-gate.txt')) -contains 31) 'requeue: the lines come back'
      $c = Read-PcCounts
      Check ([int]$c.total -eq 0) "requeue before the build: the day's slot is given back (got $($c.total))"
      Check (@($script:notes | Where-Object { $_ -like 'requeue-*' }).Count -eq 1) 'requeue: a dated note'
      $script:reason = 'live'
      Start-PcJob @{ number = 31 } $rq '' 'pc' $true 'force'
      Check ($script:linesAtRun -notmatch '(?m)^31') 'start: -RunNeedsMehdi uses up the issue''s lines too'
      Check ([int](Read-PcCounts).total -eq 1) 'requeue after the build: the slot stays used'
      $script:status = 'pass'
      function Publish-PcResults { @() }
      function Complete-PcIssue { }
      function Send-PcReplyLink { }
      Start-PcJob @{ number = 31 } $rq '' 'pc' $false 'phone-gate'
      Check (@(Get-PcGateIssues ((Read-PcGateFile 'phone-gate.txt') + "`n" + (Read-PcGateFile 'pc-gate.txt'))) -notcontains 31) 'a job that ran does not get its lines back'
      $rq2 = $rq.Clone(); $rq2.needs = 'none'
      "33 abcdef0123" | Set-Content (Join-Path $tmp3 'pc-gate.txt') -Encoding ASCII
      Start-PcJob @{ number = 33 } $rq2 '' 'pc' $false ''
      Check (-not (Test-Path (Join-Path $tmp3 'pc-gate.txt'))) 'a job opened by another rule still uses up its stale line'
    }
  } finally {
    $script:PcCfg.Root = $oldRoot
    Remove-Item $tmp3 -Recurse -Force -ErrorAction SilentlyContinue
  }

  # brim-android: the labeller must be able to push there too.
  & {
    $script:perm = @{ 'mehdiacho/brim-src' = 'write'; 'mehdiacho/brim-android' = 'read' }
    function Get-PcApiList([string]$Path) { [pscustomobject]@{ event = 'labeled'; label = [pscustomobject]@{ name = 'pc-request' }; actor = [pscustomobject]@{ login = 'someone'; type = 'User' } } }
    function Invoke-PcGh([string[]]$GhArgs, [switch]$AllowFail, [double]$TimeoutMinutes = 3) {
      $repo = ([regex]::Match($GhArgs[1], '^repos/([^/]+/[^/]+)/')).Groups[1].Value
      [pscustomobject]@{ ExitCode = 0; TimedOut = $false; StdOut = $script:perm[$repo]; StdErr = '' }
    }
    Check (Test-PcLabelTrusted 5) 'trust: write on brim-src is enough for a brim-src request'
    Check (-not (Test-PcLabelTrusted 5 @($script:PcCfg.AndroidRepo))) 'trust: a brim-android request needs write on brim-android too'
    $script:perm['mehdiacho/brim-android'] = 'admin'
    Check (Test-PcLabelTrusted 5 @($script:PcCfg.AndroidRepo)) 'trust: admin on both passes'
  }

  # Job limits cover a first clone plus a fetch and every step.
  $f2 = 2 * $script:PcCfg.Timeouts.fetch
  Check ($script:PcCfg.JobLimit.build -ge $f2 + $script:PcCfg.Timeouts.build + $script:PcCfg.Timeouts.test + 5) 'build job limit covers clone, fetch, build and test'
  Check ($script:PcCfg.JobLimit.test -ge $f2 + $script:PcCfg.Timeouts.test + 5) 'test job limit covers clone, fetch and the gradle or cargo run'
  Check ($script:PcCfg.JobLimit.live -ge $f2 + $script:PcCfg.Timeouts.build + $script:PcCfg.Timeouts.test + 30 + $script:PcCfg.Timeouts.live + $script:PcCfg.Timeouts.restore + 10) 'live job limit covers a PC run with the lock wait, the APK and the restore'

  # The music note says what will run, and gives a hashed line.
  $mreq = @{ kind = 'live'; branch = 'phase3'; commit = $sha; script = 'bench/live/x.ps1'; args = '-Pages 1'; needs = 'music' }
  $t = Format-PcNeedsNote $mreq 9 "needs-$(Get-PcRequestHash $mreq)"
  Check ($t.Contains("``9 $(Get-PcRequestHash $mreq)``") -and $t -match 'bench/live/x\.ps1' -and $t -match '-Pages 1') 'music note gives the hashed line and what runs'

  Write-Host ("self-test: {0} passed, {1} failed" -f $script:passes, $script:fails)
  $script:PcQuiet = $false
  return $script:fails
}

# ---------------------------------------------------------------------------------------------
# One pass

function Get-PcJobLimitMinutes([string]$Kind) { [int]$script:PcCfg.JobLimit[$Kind] }

function Format-PcFiles([string[]]$Paths) {
  $out = New-Object Collections.Generic.List[string]
  $shown = 0
  foreach ($p in $Paths) {
    $name = $p.Substring($p.IndexOf('/', $p.IndexOf('/') + 1) + 1)
    if ($p -match '\.png$' -and $shown -lt 12) { $out.Add("![$name]($(Get-PcResultUrl $p))"); $shown++ }
    else { $out.Add("- [$name]($(Get-PcResultUrl $p))") }
  }
  return ($out -join "`n")
}

# Keeps the branch small: allowed types only, and at most MaxUploadMB per job, smallest first.
function Limit-PcStage([string]$Stage) {
  $dropped = @()
  $budget = $script:PcCfg.MaxUploadMB * 1MB
  $total = 0
  foreach ($f in @(Get-ChildItem $Stage -Recurse -File -ErrorAction SilentlyContinue | Sort-Object Length)) {
    if ($script:PcCfg.UploadExt -notcontains $f.Extension.ToLowerInvariant() -or $total + $f.Length -gt $budget) {
      $dropped += $f.Name; Remove-Item $f.FullName -Force; continue
    }
    $total += $f.Length
  }
  return ,$dropped
}

function Test-PcHasResultComment([int]$Number) {
  $marker = "<!-- pc-result v1 issue=$Number "
  return (@(Get-PcComments $Number | Where-Object { "$($_.body)".StartsWith($marker) }).Count -gt 0)
}

# Posts the result and closes the issue. Each GitHub step is retried, and the comment is not posted
# a second time if an earlier attempt got it up (-SkipCommentIfPosted, used when repairing).
function Complete-PcIssue([int]$Number, [string]$Status, [string]$Body, [switch]$SkipCommentIfPosted) {
  $label = 'pc-done'
  if ($Status -eq 'error') { $label = 'pc-failed' }
  $posted = $false
  if ($SkipCommentIfPosted) { $posted = Invoke-PcRetry { Test-PcHasResultComment $Number } -What "reading #$Number" }
  if (-not $posted) {
    Invoke-PcRetry { Add-PcComment $Number ("<!-- pc-result v1 issue=$Number status=$Status -->`n" + $Body) } -What "commenting on #$Number" | Out-Null
  }
  Invoke-PcRetry { Set-PcLabels $Number @($label) @('pc-running', 'pc-queued', 'pc-needs-mehdi') } -What "labelling #$Number" | Out-Null
  Close-PcIssue $Number 'completed'
}

# The result again on the issue named in reply:, under a line linking back, when that issue is an
# open issue on brim-src (always brim-src, also for a repo: brim-android request). Never on a pull
# request, a public feedback issue or the request itself, and only once (a repair publishes again).
# Its marker is not pc-result, so `pc.sh wait` on that issue isn't fooled by it.
function Send-PcReplyLink([hashtable]$Req, [int]$Number, [string]$Status, [string]$Body = '') {
  if (-not $Req.reply) { return }
  if ("$($Req.reply)" -cnotmatch $script:PcRx.Reply) { Write-PcLog "#${Number}: reply is not an issue number; not posted"; return }
  $to = [int]$Req.reply
  if ($to -le 0 -or $to -eq $Number) { return }
  try {
    # gh issue view also resolves a pull request's number; its url says which it is.
    $r = Invoke-PcGh @('issue', 'view', "$to", '--repo', $script:PcCfg.Repo, '--json', 'number,title,body,labels,state,url')
    $raw = $r.StdOut | ConvertFrom-Json
    $t = ConvertTo-PcIssue $raw
    $isIssue = ("$($raw.url)" -ceq "https://github.com/$($script:PcCfg.Repo)/issues/$to")
    if ($t.number -ne $to -or -not $isIssue -or $t.state -ne 'OPEN' -or $t.labels -contains 'feedback' -or $t.body.Contains($script:PcCfg.FeedbackMark)) {
      Write-PcLog "#${Number}: reply #$to is closed, missing, a pull request or a feedback issue; not posted"; return
    }
    $marker = "<!-- pc-reply v1 from=$Number "
    if (@(Get-PcComments $to | Where-Object { "$($_.body)".StartsWith($marker) }).Count) { return }
    $link = "https://github.com/$($script:PcCfg.Repo)/issues/$Number"
    Add-PcComment $to ("$marker" + "status=$Status -->`n**PC gateway:** the $($Req.kind) job in #$Number finished with **$Status** ([the request]($link)). Its result:`n`n" + $Body)
  } catch { Write-PcLog "reply to #$to failed: $($_.Exception.Message)" }
}

# The comment a needs-Mehdi request gets: what it waits for, and for the phone, exactly what it
# will do to the phone. Every value in it passed validation. Its key carries the request's hash, so
# an edited request gets a fresh note, and the gate line it gives (`N <hash>`) opens only the
# request it describes.
function Format-PcNeedsNote([hashtable]$Req, [int]$N, [string]$Key) {
  if ($Key -eq 'secrets') {
    return "**PC gateway:** this job needs secrets (a signing or release key). The gateway never runs those, and no gate file or ``-RunNeedsMehdi`` opens it. " +
      "The coordinator (``ba220b5d``, docs/CLAIMS.md) has a local session do it by hand, on Mehdi's word, and report here. Close this issue if it's no longer needed."
  }
  $line = "$N $(Get-PcRequestHash $Req)"
  $with = ''
  if ($Req.args) { $with = ' with `' + $Req.args + '`' }
  $short = "$($Req.commit)".Substring(0, [Math]::Min(12, "$($Req.commit)".Length))
  $edit = " The line is for this request as it stands: if the request is edited, it needs a new line from a new note."
  if ($Req.needs -eq 'phone') {
    $t = "**PC gateway:** this live test needs **Mehdi's phone**, so it won't run on its own.`n`nWhat it will do to the phone, over wireless adb from the PC:`n"
    if ($Req.apk) { $t += "- install ``app-$($Req.abi)-debug.apk`` from the ``$($script:PcCfg.AndroidArtifact)`` artifact of the newest successful CI run of brim-android ``$($Req.apk.Substring(3))`` (``adb install -r``; HyperOS may ask for a tap);`n" }
    $t += "- run ``$($Req.script)``$with from ``$($Req.branch)`` at ``$short``, which drives the phone (taps, screenshots, and any settings the script changes and puts back);`n"
    $t += "- on the PC, a test Brim from that commit replaces Mehdi's for the run if the script takes ``-Exe``; his settings and his Brim are put back afterwards.`n`n"
    $t += "It runs when Mehdi (or a local session on his word) adds the line ``$line`` to ``X:\Projects\brim-tests\gateway\phone-gate.txt`` and ``adb devices`` shows the phone. The line is used up when the job starts (and put back if it's queued again before it runs).$edit Mehdi can also run it at once with ``poll.ps1 -RunNeedsMehdi $N``."
    return $t
  }
  return "**PC gateway:** this live test needs **$($Req.needs)**, which only Mehdi's PC with Mehdi at it can give, so it won't run on its own. " +
    "It runs ``$($Req.script)``$with from ``$($Req.branch)`` at ``$short``. " +
    "It runs when Mehdi (or a local session on his word) adds the line ``$line`` to ``X:\Projects\brim-tests\gateway\pc-gate.txt`` (the line is used up when the job starts), or with ``poll.ps1 -RunNeedsMehdi $N``.$edit"
}

function Read-PcJsonFile([string]$Path) {
  if (-not (Test-Path $Path)) { return $null }
  try { return (Get-Content $Path -Raw | ConvertFrom-Json) } catch { return $null }
}

function ConvertTo-PcHashtable($Obj) {
  $h = @{}
  if ($Obj) { foreach ($p in $Obj.PSObject.Properties) { $h[$p.Name] = [string]$p.Value } }
  return $h
}

# Runs one job: labels it pc-running, starts job.ps1 with a hard limit, then publishes the result.
function Start-PcJob([hashtable]$Issue, [hashtable]$Req, [string]$Text, [string]$Where, [bool]$ForcePc, [string]$Opened = '') {
  $n = $Issue.number
  $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
  $jobDir = Join-Path (Get-PcPath 'jobs') "$n-$stamp"
  New-Item -ItemType Directory (Join-Path $jobDir 'logs') -Force | Out-Null
  # A gate file's line is Mehdi's word, like -RunNeedsMehdi: the job doesn't wait on the idle rule.
  if ($Opened -eq 'phone-gate' -or $Opened -eq 'pc-gate') { $ForcePc = $true }
  Set-PcLabels $n @('pc-running') @('pc-queued', 'pc-needs-mehdi')
  # One line in a gate file opens one run: every line naming the issue, in either file and whatever
  # opened the job, is used up now, once the labels are set, and kept in request.json so a job
  # queued again before it ran gets them back (Publish-PcJob).
  $gateLines = Remove-PcGateLines $n
  (@{ issue = $n; request = $Req; text = $Text; where = $Where; forcePc = $ForcePc; opened = $Opened; stamp = $stamp; gateLines = $gateLines } | ConvertTo-Json -Depth 4) |
    Set-Content (Join-Path $jobDir 'request.json') -Encoding UTF8
  (@{ issue = $n; pid = $PID; started = (Get-Date).ToString('o'); kind = $Req.kind; jobDir = $jobDir } | ConvertTo-Json) | Set-Content (Join-Path (Get-PcPath 'state') 'running.json') -Encoding ASCII
  Add-PcCount $Req.kind
  Write-PcLog "#${n}: start $($Req.kind) $($Req.repo) $($Req.branch) $($Req.commit.Substring(0, 10)) where=$Where needs=$($Req.needs)$(if ($Opened) { " opened=$Opened" })"

  $ps = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
  $limit = Get-PcJobLimitMinutes $Req.kind
  $r = Invoke-PcProcess -File $ps -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $PSScriptRoot 'job.ps1'), '-JobDir', $jobDir) -TimeoutMinutes $limit -LogPath (Join-Path $jobDir 'logs\job.log')
  $resFile = Join-Path $jobDir 'result.json'
  if ($r.TimedOut -or -not (Test-Path $resFile)) {
    # The job died before its own clean-up: a PC live run may have left Mehdi's settings swapped.
    Remove-Item (Join-Path (Get-PcPath 'state') 'job.json') -ErrorAction SilentlyContinue
    try { Invoke-PcRestoreAfterCrash | Out-Null } catch { Write-PcLog "#${n}: restoring after the stopped job failed: $($_.Exception.Message)" }
    $why = "the job process exited $($r.ExitCode) without a result"
    if ($r.TimedOut) { $why = "the job hit the gateway's $limit min limit and was stopped" }
    $res = [pscustomobject]@{ status = 'error'; lines = @("**Error:** $why"); answer = ''; requeueReason = '' }
    ($res | ConvertTo-Json -Depth 5) | Set-Content $resFile -Encoding UTF8
  }
  Publish-PcJob $n $jobDir
}

# Posts what a finished job left in its folder (result.json, stage\). Safe to run again on the same
# folder: uploaded paths are remembered in published.json, and the comment is not posted twice when
# -Repair is set. Used right after a job, and by Repair-PcRunning when GitHub failed the first time.
function Publish-PcJob([int]$n, [string]$JobDir, [switch]$Repair) {
  $job = Read-PcJsonFile (Join-Path $JobDir 'request.json')
  $res = Read-PcJsonFile (Join-Path $JobDir 'result.json')
  if (-not $job -or -not $res) { throw "job folder $JobDir has no request or result" }
  $Req = ConvertTo-PcHashtable $job.request
  $stamp = "$($job.stamp)"
  $Where = "$($job.where)"
  $status = "$($res.status)"
  if ($status -eq 'requeue') {
    # Nothing ran: Mehdi's gate lines go back, so the job runs on his word when it can, rather than
    # falling back to pc-needs-mehdi and waiting for a line he already wrote.
    if ($job.gateLines) {
      foreach ($p in $job.gateLines.PSObject.Properties) {
        if (@('phone-gate.txt', 'pc-gate.txt') -contains $p.Name) { Add-PcGateLines $p.Name @($p.Value | ForEach-Object { "$_" }) }
      }
    }
    Set-PcLabels $n @('pc-queued') @('pc-running')
    if ("$($res.requeueReason)" -eq 'device') {
      # Queued again before anything was built: the day's slot is given back.
      Add-PcCount $Req.kind -1
    }
    if ("$($res.requeueReason)" -eq 'usage-limit') {
      # Give the day's ask slot back, and hold asks for a while instead of retrying every pass.
      Add-PcCount 'ask' -1
      Set-PcAskHold $script:PcCfg.AskHoldMinutes
      Add-PcNoteOnce $n 'ask-hold' "**PC gateway:** the PC's Claude hit a usage or rate limit, so this ask is queued again. Asks wait $($script:PcCfg.AskHoldMinutes) min before the next try." | Out-Null
      Write-PcLog "#${n}: requeued (Claude usage or rate limit)"
    } else {
      $why = (@($res.lines) | Select-Object -Last 1)
      # One note a day, so a device that keeps dropping out still shows on the issue.
      Add-PcNoteOnce $n ('requeue-' + (Get-Date -Format 'yyyyMMdd')) "**PC gateway:** it couldn't run the live test yet, so it is queued again and waits for its gate (any gate-file line it had was put back). $why" | Out-Null
      Write-PcLog "#${n}: requeued: $why"
    }
    Remove-Item (Join-Path (Get-PcPath 'state') 'running.json') -ErrorAction SilentlyContinue
    return
  }

  $stage = Join-Path $JobDir 'stage'
  $pubFile = Join-Path $JobDir 'published.json'
  $pub = Read-PcJsonFile $pubFile
  $paths = @(); $pubErr = ''; $dropped = @()
  if ($pub) {
    $paths = @($pub.paths | Where-Object { $_ }); $dropped = @($pub.dropped | Where-Object { $_ }); $pubErr = "$($pub.error)"
  } else {
    $dropped = Limit-PcStage $stage
    try { $paths = @(Publish-PcResults $n $stamp $stage) } catch { $pubErr = $_.Exception.Message; Write-PcLog "#${n}: publishing results failed: $pubErr" }
    (@{ paths = @($paths); dropped = @($dropped); error = $pubErr } | ConvertTo-Json -Depth 3) | Set-Content $pubFile -Encoding UTF8
  }

  # (PowerShell names are case-blind: $placeText, not $where, or it would overwrite $Where.)
  $placeText = ''
  if ($Req.kind -eq 'live') { $placeText = " in the $(if ($Where -eq 'vm') { 'NAS test VM' } else { 'PC' })" }
  $repoText = ''
  if ($Req.repo -eq 'brim-android') { $repoText = 'brim-android ' }
  $body = "**PC gateway: $($Req.kind) $status**$placeText, $repoText``$($Req.branch)`` at ``$($Req.commit.Substring(0, 12))``, for $($Req.from).`n`n"
  $body += (@($res.lines) -join "`n`n")
  # The answer is the agent's own text: keep any @name in it from pinging people.
  if ($Req.kind -eq 'ask' -and $res.answer) { $body += "`n`n### Answer`n`n" + ("$($res.answer)" -replace '@(?=[A-Za-z0-9])', '@<!-- -->') }
  if ($paths.Count) {
    $body += "`n`n### Files`n`n" + (Format-PcFiles $paths)
    $body += "`n`nAll of them: ``git fetch origin pc-results`` then look in ``$n/$stamp/``, or ``tools/pc.sh results $n``."
  }
  if ($pubErr) { $body += "`n`nThe files could not be uploaded: $pubErr" }
  if ($dropped.Count) { $body += "`n`nLeft out (type or the $($script:PcCfg.MaxUploadMB) MB limit): $(($dropped | Select-Object -First 20) -join ', ')" }
  Complete-PcIssue $n $status $body -SkipCommentIfPosted:$Repair
  Send-PcReplyLink $Req $n $status $body
  Remove-Item (Join-Path (Get-PcPath 'state') 'running.json') -ErrorAction SilentlyContinue
  Write-PcLog "#${n}: finished $status ($($paths.Count) files)"
}

# A job process whose poller died (task time limit, crash) may still be running: stop it.
function Stop-PcOrphanJob {
  $f = Join-Path (Get-PcPath 'state') 'job.json'
  $j = Read-PcJsonFile $f
  if ($j -and $j.pid) {
    $p = Get-Process -Id ([int]$j.pid) -ErrorAction SilentlyContinue
    if ($p) {
      $same = $false
      try { $same = ($p.StartTime.ToUniversalTime().ToString('o') -eq "$($j.started)") } catch { }
      if ($same) {
        Write-PcLog "job process $($j.pid) for #$($j.issue) outlived its poller; stopping it"
        [PcRunner]::KillTree([int]$j.pid)
      }
    }
  }
  Remove-Item $f -ErrorAction SilentlyContinue
}

# The newest job folder for issue $n, or $null.
function Get-PcLastJobDir([int]$n) {
  $jobs = Get-PcPath 'jobs'
  if (-not (Test-Path $jobs)) { return $null }
  $d = Get-ChildItem $jobs -Directory -Filter "$n-*" -ErrorAction SilentlyContinue | Where-Object { $_.Name -match "^$n-\d{8}-\d{6}$" } |
    Sort-Object Name -Descending | Select-Object -First 1
  if ($d) { return $d.FullName }
  return $null
}

# A pc-running issue while this pass holds the gateway lock has no live job behind it. If its job
# finished and only posting failed (GitHub was down), post that result; otherwise mark it failed.
function Repair-PcRunning {
  Stop-PcOrphanJob
  try { Invoke-PcRestoreAfterCrash | Out-Null } catch { Write-PcLog "restoring after a stopped live run failed: $($_.Exception.Message)" }
  Remove-Item (Join-Path (Get-PcPath 'state') 'ask-token.json') -ErrorAction SilentlyContinue
  foreach ($n in @(Get-PcIssueList 'pc-running')) {
    $dir = Get-PcLastJobDir $n
    if ($dir -and (Test-Path (Join-Path $dir 'result.json'))) {
      Write-PcLog "#${n}: pc-running, but its job finished; posting the result again"
      try { Publish-PcJob $n $dir -Repair; continue } catch { Write-PcLog "#${n}: posting the saved result failed: $($_.Exception.Message)" }
    }
    Write-PcLog "#${n}: pc-running with no gateway job alive; marking failed"
    $msg = "**PC gateway:** this job stopped part way (the PC restarted, or the gateway crashed or was stopped). Nothing else will be posted. Open a new request if it's still needed."
    Complete-PcIssue $n 'error' $msg -SkipCommentIfPosted
    # The reply: issue hears about it too, from the request the job folder kept.
    $job = $null
    if ($dir) { $job = Read-PcJsonFile (Join-Path $dir 'request.json') }
    if ($job -and [int]$job.issue -eq $n) { Send-PcReplyLink (ConvertTo-PcHashtable $job.request) $n 'error' $msg }
  }
  Remove-Item (Join-Path (Get-PcPath 'state') 'running.json') -ErrorAction SilentlyContinue
}

function Clear-PcOld {
  foreach ($w in @('current', 'ask', 'sub')) { if (Test-Path (Get-PcWtPath $w)) { Remove-PcWorktree $w } }
  if (Test-Path (Get-PcWtPath 'current' 'brim-android')) { Remove-PcWorktree 'current' 'brim-android' }
  $jobs = Get-PcPath 'jobs'
  if (Test-Path $jobs) {
    Get-ChildItem $jobs -Directory | Sort-Object LastWriteTime -Descending | Select-Object -Skip 40 |
      ForEach-Object { Remove-Item $_.FullName -Recurse -Force -ErrorAction SilentlyContinue }
  }
  # The shared cargo target dir only grows (stale deps and fingerprints): once a day, empty it when
  # it is past TargetMaxGB. The next build is a full one.
  $mark = Join-Path (Get-PcPath 'state') 'target-checked.txt'
  $today = (Get-Date).ToString('yyyy-MM-dd')
  $target = Get-PcPath 'target'
  if ((Test-Path $target) -and -not ((Test-Path $mark) -and "$(Get-Content $mark -Raw)".Trim() -eq $today)) {
    $today | Set-Content $mark -Encoding ASCII
    $bytes = (Get-ChildItem $target -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum
    if ($bytes -gt $script:PcCfg.TargetMaxGB * 1GB) {
      Write-PcLog "the shared target dir is $([math]::Round($bytes / 1GB, 1)) GB; emptying it"
      Remove-Item $target -Recurse -Force -ErrorAction SilentlyContinue
    }
  }
}

# The self-test runs here, after every function above, so it can call (and stub) them.
if ($SelfTest) {
  $f = Invoke-PcSelfTest
  if ($f -gt 0) { exit 1 } else { exit 0 }
}

if (Test-PcPaused) { Write-PcLog 'paused (paused.txt exists); doing nothing'; exit 0 }
foreach ($d in @('state', 'jobs', 'log')) { New-Item -ItemType Directory (Get-PcPath $d) -Force | Out-Null }

$lock = New-Object System.Threading.Mutex($false, 'Global\BrimPcGateway')
$held = $false
try { $held = $lock.WaitOne(0) } catch [System.Threading.AbandonedMutexException] { $held = $true }
if (-not $held -and -not $DryRun) {
  $lock.Dispose()
  if ($RunNeedsMehdi) { Write-Host "pc gateway: another gateway pass is running (a job may be building); try again when it finishes. #$RunNeedsMehdi was NOT started."; exit 1 }
  exit 0
}
if ($Once -or $RunNeedsMehdi) { $MaxJobs = 1 }
$prefix = ''
if ($DryRun) { $prefix = '[dry run] ' }
try {
  $script:PcSecrets = Get-PcSecretValues
  # Mehdi's -RunNeedsMehdi run is about one issue: no repair, no clean-up, nothing else first.
  if (-not $DryRun -and -not $RunNeedsMehdi) { Repair-PcRunning; Clear-PcOld }
  $ran = 0
  $issues = @(Get-PcOpenRequests | Sort-Object { $_.number })
  if ($RunNeedsMehdi) {
    $issues = @($issues | Where-Object { $_.number -eq $RunNeedsMehdi })
    if ($issues.Count -eq 0) { Write-Host "pc gateway: #$RunNeedsMehdi is not an open pc-request issue." }
  }
  if ($DryRun) { Write-Host "[dry run] $($issues.Count) open pc-request issue(s) on $($script:PcCfg.Repo)" }
  # Issues Mehdi (or a local session on his word) has named in a gate file: their pc-needs-mehdi
  # label no longer keeps them out; the gate decision (which checks the line's request hash) says
  # whether they run now.
  $phoneLines = @(Get-PcGateEntries (Read-PcGateFile 'phone-gate.txt'))
  $pcLines = @(Get-PcGateEntries (Read-PcGateFile 'pc-gate.txt'))
  $namedAll = @(@($phoneLines) + @($pcLines) | ForEach-Object { [int]$_.Number })
  foreach ($iss in $issues) {
    $n = $iss.number
    $force = ($RunNeedsMehdi -eq $n)
    $named = ($namedAll -contains $n)
    $hadNeedsMehdi = ($iss.labels -contains 'pc-needs-mehdi')
    if ($force -or $named) { $iss.labels = @($iss.labels | Where-Object { $_ -ne 'pc-needs-mehdi' }) }
    $iss.labelTrusted = $true
    $g = Test-PcIssueGate $iss
    if ($g.Action -eq 'consider') {
      $iss.labelTrusted = Test-PcLabelTrusted $n
      $g = Test-PcIssueGate $iss
    }
    if ($g.Action -ne 'consider') {
      if ($force) { Write-Host "pc gateway: #${n} can't run: $($g.Reason)" }
      if (@('pc-running', 'pc-done', 'pc-failed', 'pc-rejected', 'pc-needs-mehdi') | Where-Object { $iss.labels -contains $_ }) { continue }
      Write-PcLog "$prefix#${n}: skipped: $($g.Reason)"; continue
    }
    $p = ConvertFrom-PcRequest $iss.body
    if (-not $p.Ok) {
      Write-PcLog "$prefix#${n}: rejected: $($p.Error)"
      if (-not $DryRun) {
        Add-PcComment $n ("<!-- pc-result v1 issue=$n status=error -->`n**PC gateway: rejected.** $($p.Error).`n`nFix the block and open a new request (docs/PC-GATEWAY.md has the format); this one is closed.")
        Set-PcLabels $n @('pc-rejected') @('pc-queued')
        Close-PcIssue $n 'not planned'
      }
      continue
    }
    $req = $p.Request
    if ($ran -ge $MaxJobs) {
      Write-PcLog "$prefix#${n}: waits for the next pass"
      if (-not $DryRun -and $iss.labels -notcontains 'pc-queued') { Set-PcLabels $n @('pc-queued') }
      continue
    }
    # adb and the emulator are only asked when a phone or emulator job gets that far (scriptblocks).
    $state = (Get-PcPcGateState) + @{ Now = (Get-Date); Paused = (Test-PcPaused); Counts = (Read-PcCounts); VmReachable = { Test-PcVmReachable }; ForcePc = $force; AskHoldUntil = (Get-PcAskHold)
      Issue = $n; PhoneNamed = $phoneLines; PcNamed = $pcLines; AdbPhone = { Get-PcPhoneSerial }; EmulatorReady = { Test-PcEmulatorReady } }
    $d = Get-PcGateDecision $req $state
    Write-PcLog "$prefix#${n}: $($req.kind) $($req.repo) $($req.branch) -> $($d.Action) $($d.Where) $($d.Opened) $($d.Reason)"
    if ($force) { Write-Host "pc gateway: #${n}: $($d.Action) $($d.Where) $($d.Reason)" }
    if ($DryRun) { continue }
    switch ($d.Action) {
      'paused' { break }
      'needs-mehdi' {
        if ($named -and -not $force) {
          # A line that can't open this request (the wrong file, a stale or missing hash, needs:
          # secrets) would otherwise keep the issue in every pass, with GitHub calls each time.
          Remove-PcGateLines $n | Out-Null
          Write-PcLog "#${n}: a gate file names it, but $($d.Reason); its line was removed"
        }
        if (-not $hadNeedsMehdi -or $iss.labels -contains 'pc-queued') { Set-PcLabels $n @('pc-needs-mehdi') @('pc-queued') }
        Add-PcNoteOnce $n $d.Key (Format-PcNeedsNote $req $n $d.Key) | Out-Null
      }
      'wait' {
        if ($iss.labels -notcontains 'pc-queued') { Set-PcLabels $n @('pc-queued') }
        Add-PcNoteOnce $n $d.Key "**PC gateway:** queued: $($d.Reason). It runs by itself once that changes." | Out-Null
      }
      'run' {
        # The list may be old by now (an earlier job in this pass can take hours): a closed,
        # relabelled or edited issue is not run from the stale copy.
        $why = Test-PcStillRunnable $iss (Get-PcIssueNow $n) ($force -or $named)
        # brim-android code (its tests, or an APK from its CI) also needs a labeller who can push there.
        if (-not $why -and ($req.repo -eq 'brim-android' -or $req.apk) -and -not (Test-PcLabelTrusted $n @($script:PcCfg.AndroidRepo))) {
          $why = 'pc-request was not added by someone with write access to brim-android'
        }
        if ($why) {
          Write-PcLog "#${n}: not started: $why"
          if ($force) { Write-Host "pc gateway: #${n} not started: $why" }
          break
        }
        # Start-PcJob uses up the issue's gate lines (and puts them back if it is queued again).
        Start-PcJob $iss $req $p.Text $d.Where $force $d.Opened
        $ran++
      }
    }
    if ($d.Action -eq 'paused') { break }
  }
} catch {
  Write-PcLog "poll error: $($_.Exception.Message)"
  exit 1
} finally {
  if ($held) { $lock.ReleaseMutex() }
  $lock.Dispose()
}
exit 0
