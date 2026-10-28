# Build, sign and hash every add-on, and write the catalogue Brim reads (addons.json), all into
# -Out (dist\ by default, so release.ps1 uploads them with the rest).
#
#   pwsh packaging\addons.ps1 [-Out dir] [-BaseUrl url] [-Pfx path] [-PasswordFile path] [-NoBuild]
#
# Each add-on is a crate under addons\ (all but the sdk) with a [package.metadata.brim] table:
# name, icon and cost. Its file is brim-<id>-<version>.exe, and the catalogue lists it at
# <BaseUrl>/<file>. BaseUrl defaults to this release's download folder on GitHub; for a test
# catalogue, pass a file:/// or http://127.0.0.1 folder instead (Brim allows those only when
# BRIM_ADDONS_FEED is set).
#
# The signing key never lives in the repo; by default it is read from ~\.secrets.
param(
    [string] $Out = '',
    [string] $BaseUrl = '',
    [string] $Pfx = "$HOME\.secrets\brim-signing.pfx",
    [string] $PasswordFile = "$HOME\.secrets\brim-signing.password.txt",
    [string] $Repo = 'mehdiacho/brim',
    [switch] $NoBuild
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Set-Location $root
if (-not $Out) { $Out = Join-Path $root 'dist' }
New-Item -ItemType Directory -Force $Out | Out-Null

$signtool = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin\*\x64\signtool.exe' | Sort-Object FullName | Select-Object -Last 1
if (-not $signtool) { throw 'Windows SDK not found (signtool.exe)' }
$meta = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
$brim = ($meta.packages | Where-Object name -eq 'brim').version
if (-not $BaseUrl) { $BaseUrl = "https://github.com/$Repo/releases/download/v$brim" }
$BaseUrl = $BaseUrl.TrimEnd('/')
$addons = $meta.packages | Where-Object { $_.manifest_path -like "*\addons\*" -and $_.metadata.brim }
if (-not $addons) { throw 'no add-ons with [package.metadata.brim] found' }

if (-not $NoBuild) {
    cargo build --release @($addons | ForEach-Object { '-p'; $_.name })
    if ($LASTEXITCODE) { throw 'cargo build failed' }
}

$password = (Get-Content $PasswordFile -Raw).Trim()
$list = foreach ($p in $addons) {
    $id = $p.name -replace '^brim-', ''
    if ($id -notmatch '^[a-z0-9][a-z0-9-]{0,31}$') { throw "bad add-on id: $id" }
    $file = "brim-$id-$($p.version).exe"
    $dest = Join-Path $Out $file
    Copy-Item "target\release\$($p.name).exe" $dest -Force
    # A timestamp keeps the signature valid after the cert expires; skip it if offline.
    & $signtool.FullName sign /q /fd SHA256 /f $Pfx /p $password /tr http://timestamp.digicert.com /td SHA256 $dest
    if ($LASTEXITCODE) {
        Write-Warning "timestamping failed for $file; signing without a timestamp"
        & $signtool.FullName sign /q /fd SHA256 /f $Pfx /p $password $dest
        if ($LASTEXITCODE) { throw "signing failed: $file" }
    }
    $m = $p.metadata.brim
    [ordered]@{
        id       = $id
        name     = $m.name
        version  = $p.version
        icon     = $m.icon
        cost     = $m.cost
        url      = "$BaseUrl/$file"
        sha256   = (Get-FileHash $dest -Algorithm SHA256).Hash.ToLower()
        size     = (Get-Item $dest).Length
        min_brim = if ($m.min_brim) { $m.min_brim } else { $brim }
    }
}
[ordered]@{ v = 1; brim = $brim; addons = @($list) } | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $Out 'addons.json') -Encoding utf8
$list | ForEach-Object { [pscustomobject]$_ } | Select-Object id, version, size, sha256 | Format-Table -AutoSize
