# Ship phase3 as a release, the whole of "Releasing" in docs/HANDOFF.md after the version bump:
# test, move master up to phase3 and push both, build/sign/publish (release.ps1), check the update
# feed, tag, and start Brim again. Stops at the first thing that fails, before anything is public
# if it can. Run it from the main checkout with phase3 checked out and the version already bumped:
#
#   pwsh -NoProfile -File packaging\ship.ps1 [-Notes "what's new"] [-SkipTests]
#
# Without -Notes it reads packaging\notes-<version>.txt. It takes the live-test lock, since it kills
# and restarts Brim. The work-log entry is still yours to write.
param(
    [string] $Notes = '',
    [switch] $SkipTests
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Set-Location $root

# Take turns with live tests: run through bench\live\run.ps1 unless it's already holding the lock.
if (-not $env:BRIM_LIVE_HELD) {
    $with = @(if ($Notes) { "-Notes '$($Notes.Replace("'", "''"))'" }; if ($SkipTests) { '-SkipTests' }) -join ' '
    & "$root\bench\live\run.ps1" $PSCommandPath $with
    return
}

function Step($text) { Write-Host "`n== $text" -ForegroundColor Cyan }
function Invoke-Git { git @args; if ($LASTEXITCODE) { throw "git $($args -join ' ') failed" } }

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$tag = "v$version"
if (-not $Notes) {
    $file = "$PSScriptRoot\notes-$version.txt"
    if (-not (Test-Path $file)) { throw "no -Notes and no $file" }
    $Notes = (Get-Content $file -Raw).Trim()
}

Step "Checking before Brim $version"
if ((git rev-parse --abbrev-ref HEAD) -ne 'phase3') { throw 'check out phase3 in this checkout first' }
if (git status --porcelain --untracked-files=no) { throw 'this checkout has uncommitted changes' }
Invoke-Git fetch origin --tags
Invoke-Git merge --ff-only origin/phase3
git merge-base --is-ancestor origin/master HEAD
if ($LASTEXITCODE) { throw 'master has commits phase3 lacks; merge them first' }
if (git tag --list $tag) { throw "$tag already exists" }
gh auth status *> $null
if ($LASTEXITCODE) { throw 'gh is not signed in (gh auth login)' }
gh release view $tag --repo mehdiacho/brim *> $null
if (-not $LASTEXITCODE) { throw "the $tag release already exists on mehdiacho/brim" }

Step 'Stopping Brim'
Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 400

if (-not $SkipTests) {
    Step 'cargo test --release'
    cargo test --release
    if ($LASTEXITCODE) { throw 'tests failed; nothing was pushed or released' }
}

Step 'Moving master up to phase3 and pushing both'
Invoke-Git branch -f master phase3
Invoke-Git push origin master phase3

Step "Building, signing and publishing $tag"
& "$PSScriptRoot\release.ps1" -Notes $Notes

Step 'Checking the update feed'
$feed = $null
foreach ($try in 1..10) {
    try { $feed = Invoke-RestMethod 'https://github.com/mehdiacho/brim/releases/latest/download/latest.json' } catch { }
    if ($feed.version -eq $version) { break }
    Start-Sleep -Seconds 6
}
if ($feed.version -ne $version) { throw "latest.json still reports $($feed.version), not $version" }
$sha = (Get-FileHash "$root\dist\Brim-portable.exe" -Algorithm SHA256).Hash
if ($feed.portable.sha256 -ne $sha) { throw "latest.json's portable.sha256 doesn't match dist\Brim-portable.exe" }
"latest.json reports $version and the portable exe's checksum matches"

Step "Tagging $tag"
Invoke-Git tag -a $tag -m "Brim $version" HEAD
Invoke-Git push origin $tag

Step 'Starting Brim again'
Remove-Item Env:BRIM_LOG -ErrorAction SilentlyContinue
Start-Process "$root\target\release\brim.exe"

Write-Host "`nBrim $version is out: https://github.com/mehdiacho/brim/releases/tag/$tag" -ForegroundColor Green
