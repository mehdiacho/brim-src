# Build dist\ and publish it as a GitHub release on the public repo.
#
#   pwsh packaging\release.ps1 [-Notes "what changed"] [-Repo owner/name]
#
# The tag is v<Cargo version>. Releases are not marked pre-release: the updater follows
# releases/latest, which skips pre-releases.
param(
    [string] $Notes = '',
    [string] $Repo = 'mehdiacho/brim'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
& "$PSScriptRoot\build.ps1" -Repo $Repo
$version = (Get-Content "$root\dist\latest.json" | ConvertFrom-Json).version
$tag = "v$version"

$body = @"
$Notes

**Download:** ``Brim-portable.exe``, a single exe you can run from any folder.

**Or install the MSIX:** first trust ``Brim.cer`` (right-click → Install Certificate → Local Machine → Place in *Trusted People*), then open ``Brim.msix``.

Brim checks for updates by itself. ``SHA256SUMS.txt`` lists the checksums.
"@
$files = Get-ChildItem "$root\dist" -File | ForEach-Object FullName
gh release create $tag @files --repo $Repo --title "Brim $version (beta)" --notes $body.Trim()
if ($LASTEXITCODE) { throw 'gh release create failed' }
"released $tag on $Repo"
